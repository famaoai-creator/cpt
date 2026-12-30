//! Loopback HTTP + SSE stage server for interactive multimedia companion sessions.

mod http;
mod media;

pub use http::{read_http_request, read_http_request_from, Request, Response};
pub use media::{parse_desk_reply, synthesize_demo_wav};

use crate::bridge::FusionEngine;
use crate::pack::{load_and_verify, CharacterPack, CharacterSummary, MouthAnchor, MouthMode, StarterPreset, STARTER_ASSET_KEYS};
use crate::source::{fetch_compartment_snapshot, list_compartments};
use crate::state::{reduce_snapshot, CompanionState, Locale, SnapshotInput};
use http::{check_loopback_origin, err_json, has_key, ok_json, serve_sse, write_http_response, CSP};
use media::{encode_base64, handle_say, handle_voice, serve_pack_asset};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const INDEX_HTML: &str = include_str!("../../assets/index.html");
const APP_CSS: &str = include_str!("../../assets/app.css");
const APP_JS: &str = include_str!("../../assets/app.js");
const CLIENT_MJS: &str = include_str!("../../adapters/companion-client.mjs");
const RENDERERS_MJS: &str = include_str!("../../adapters/renderers.mjs");

const MAX_ACTIVE_CONNS: usize = 64;
const MAX_PACKS_DISCOVERED: usize = 64;
const MAX_PLUGIN_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum PackEntry {
    Builtin { preset: StarterPreset, summary: CharacterSummary },
    Disk { root: PathBuf, pack: Box<CharacterPack>, summary: CharacterSummary },
}

impl PackEntry {
    pub fn id(&self) -> &str {
        match self {
            Self::Builtin { summary, .. } | Self::Disk { summary, .. } => &summary.id,
        }
    }

    pub fn summary(&self) -> &CharacterSummary {
        match self {
            Self::Builtin { summary, .. } | Self::Disk { summary, .. } => summary,
        }
    }

    pub fn consent_ref(&self) -> Option<&str> {
        match self {
            Self::Builtin { .. } => None,
            Self::Disk { pack, .. } => pack.disclosure.consent_ref.as_deref(),
        }
    }

    pub fn mouth_mode(&self) -> MouthMode {
        match self {
            Self::Builtin { .. } => MouthMode::Frames,
            Self::Disk { pack, .. } => pack.mouth_mode.unwrap_or(MouthMode::Auto),
        }
    }

    pub fn mouth_anchor(&self) -> MouthAnchor {
        match self {
            Self::Builtin { .. } => MouthAnchor { x: 0.5, y: 0.62, width: 0.20 },
            Self::Disk { pack, .. } => pack.mouth_anchor.clone().unwrap_or(MouthAnchor { x: 0.5, y: 0.65, width: 0.20 }),
        }
    }

    pub fn asset_keys(&self) -> Vec<String> {
        match self {
            Self::Builtin { .. } => STARTER_ASSET_KEYS.iter().map(|s| (*s).to_owned()).collect(),
            Self::Disk { pack, .. } => pack.assets.keys().cloned().collect(),
        }
    }
}

/// Who turns what the person says into text.
pub enum Stt {
    /// Whoever the person lets hear the compartment (`[cpt.uses.dictate]` of ext/companion.toml).
    Use,
    /// A program that takes the WAV and answers `cpt.voice-utterance/1`, and its arguments.
    Program(PathBuf, Vec<String>),
}

pub struct ServerConfig {
    pub compartment: String,
    pub locale: Locale,
    pub pack: Option<(PathBuf, CharacterPack)>,
    pub packs_dir: Option<PathBuf>,
    pub default_pack: Option<String>,
    pub compartment_packs: BTreeMap<String, String>,
    pub cpt_exe: Option<PathBuf>,
    pub root: Option<PathBuf>,
    pub desk_exe: Option<PathBuf>,
    pub voice_stt: Option<Stt>,
    pub tts: Option<(PathBuf, Vec<String>)>,
    pub renderer_plugin: Option<PathBuf>,
    pub offline: bool,
    pub port: u16,
}

/// Verify that an external renderer plugin path is an absolute, non-symlink `.js`/`.mjs` file.
pub fn validate_renderer_plugin_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("--renderer-plugin {}: must be an absolute path", path.display()));
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "js" && ext != "mjs" {
        return Err(format!("--renderer-plugin {}: expected .js or .mjs file", path.display()));
    }
    let meta = fs::symlink_metadata(path).map_err(|e| format!("--renderer-plugin {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("--renderer-plugin {}: must be a regular non-symlink file", path.display()));
    }
    Ok(())
}

pub struct Server {
    pub listener: TcpListener,
    pub port: u16,
    pub key: String,
    pub state: Arc<SharedState>,
}

pub struct SharedState {
    pub cfg: ServerConfig,
    pub catalog: Mutex<Vec<PackEntry>>,
    pub active_pack: Mutex<String>,
    pub engine: Mutex<FusionEngine>,
    pub locale: Mutex<Locale>,
    pub subscribers: Mutex<Vec<(u64, SyncSender<Value>)>>,
    pub next_sub_id: AtomicU64,
    pub active_conns: AtomicUsize,
    pub turn_busy: AtomicBool,
}

fn discover_packs(
    explicit: Option<(PathBuf, CharacterPack)>,
    packs_dir: Option<&Path>,
    preferred_id: Option<&str>,
) -> Result<(Vec<PackEntry>, String), String> {
    let mut entries = Vec::new();
    let mut active_id = String::new();

    if let Some((root, pack)) = explicit {
        active_id = pack.id.clone();
        let summary = CharacterSummary::from_pack(&pack);
        entries.push(PackEntry::Disk { root, pack: Box::new(pack), summary });
    }

    if let Some(dir) = packs_dir {
        let meta = fs::symlink_metadata(dir).map_err(|e| format!("--packs-dir {}: {e}", dir.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("--packs-dir {}: must be a non-symlink directory", dir.display()));
        }
        let mut subdirs: Vec<PathBuf> = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().map(|e| e.path()).collect();
        subdirs.sort();
        for sub in subdirs.into_iter().take(MAX_PACKS_DISCOVERED) {
            let Ok(m) = fs::symlink_metadata(&sub) else { continue };
            if m.file_type().is_symlink() || !m.is_dir() || !sub.join("pack.json").is_file() {
                continue;
            }
            match load_and_verify(&sub) {
                Ok(pack) => {
                    if !entries.iter().any(|e| e.id() == pack.id) {
                        let summary = CharacterSummary::from_pack(&pack);
                        entries.push(PackEntry::Disk { root: sub, pack: Box::new(pack), summary });
                    }
                }
                Err(err) => eprintln!("cpt-companion: skipping pack {}: {err}", sub.display()),
            }
        }
    }

    for preset in [StarterPreset::Fox, StarterPreset::Owl, StarterPreset::Guide] {
        let summary = CharacterSummary::builtin(preset);
        if !entries.iter().any(|e| e.id() == summary.id) {
            entries.push(PackEntry::Builtin { preset, summary });
        }
    }

    if active_id.is_empty() {
        if let Some(pref) = preferred_id.filter(|id| entries.iter().any(|e| e.id() == *id)) {
            active_id = pref.to_owned();
        } else {
            active_id = entries.first().map(|e| e.id().to_owned()).unwrap_or_else(|| "cpt-fox".into());
        }
    }
    Ok((entries, active_id))
}

impl SharedState {
    pub fn broadcast(&self, payload: &Value) {
        let mut subs = self.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        subs.retain(|(_, tx)| tx.try_send(payload.clone()).is_ok());
    }

    pub fn active_entry(&self) -> PackEntry {
        let id = self.active_pack.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let cat = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
        cat.iter().find(|e| e.id() == id).cloned().unwrap_or_else(|| cat[0].clone())
    }

    fn select_pack_if_available(&self, pack_id: &str) -> Result<Option<PackEntry>, String> {
        let chosen = {
            let mut cat = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
            let Some(pos) = cat.iter().position(|e| e.id() == pack_id) else {
                return Ok(None);
            };
            if let PackEntry::Disk { root, .. } = &cat[pos] {
                let fresh = load_and_verify(root).map_err(|e| format!("pack verification failed: {e}"))?;
                let summary = CharacterSummary::from_pack(&fresh);
                cat[pos] = PackEntry::Disk { root: root.clone(), pack: Box::new(fresh), summary };
            }
            cat[pos].clone()
        };
        *self.active_pack.lock().unwrap_or_else(|e| e.into_inner()) = chosen.id().to_owned();
        Ok(Some(chosen))
    }

    pub fn info_json(&self) -> Value {
        let (comp, loc) = {
            let eng = self.engine.lock().unwrap_or_else(|e| e.into_inner());
            let loc = *self.locale.lock().unwrap_or_else(|e| e.into_inner());
            (eng.base().compartment.clone(), loc)
        };
        let compartments = if self.cfg.offline {
            vec![comp.clone()]
        } else if let (Some(cpt), Some(root)) = (self.cfg.cpt_exe.as_deref(), self.cfg.root.as_deref()) {
            list_compartments(cpt, root).unwrap_or_else(|_| vec![comp.clone()])
        } else {
            vec![comp.clone()]
        };
        let active = self.active_entry();
        let packs: Vec<Value> = {
            let cat = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
            cat.iter()
                .map(|entry| {
                    let s = entry.summary();
                    json!({
                        "id": s.id,
                        "kind": s.kind,
                        "renderer": s.renderer,
                        "display_name_ja": s.display_name_ja,
                        "display_name_en": s.display_name_en,
                        "badge_ja": s.badge_ja,
                        "badge_en": s.badge_en,
                        "consent_ref": entry.consent_ref(),
                    })
                })
                .collect()
        };
        json!({
            "compartment": comp,
            "compartments": compartments,
            "locale": loc,
            "active_pack": active.id(),
            "packs": packs,
            "renderer": active.summary().renderer,
            "mouth_mode": active.mouth_mode(),
            "mouth_anchor": active.mouth_anchor(),
            "asset_keys": active.asset_keys(),
            "consent_ref": active.consent_ref(),
            "desk_configured": self.cfg.desk_exe.is_some(),
            "voice_stt_configured": self.cfg.voice_stt.is_some(),
            "tts_configured": self.cfg.tts.is_some(),
            "renderer_plugin_configured": self.cfg.renderer_plugin.is_some(),
            "offline": self.cfg.offline,
        })
    }

    pub fn refresh_compartment(&self, compartment: &str, locale: Locale) -> Result<CompanionState, String> {
        let summary = self.active_entry().summary().clone();
        if self.cfg.offline {
            return reduce_snapshot(&SnapshotInput {
                compartment,
                locale,
                pack: &summary,
                queue_items: &[],
                hold_items: &[],
                work_items: &[],
                session_items: &[],
                desk_thinking: false,
                at_unix: cpt_client::now_unix(),
            });
        }
        let cpt = self.cfg.cpt_exe.as_deref().ok_or("missing cpt binary")?;
        let root = self.cfg.root.as_deref().ok_or("missing managed root")?;
        fetch_compartment_snapshot(cpt, root, compartment, locale, &summary)
    }
}

pub fn build_shared_state(cfg: ServerConfig) -> Result<Arc<SharedState>, String> {
    let preferred = cfg.compartment_packs.get(&cfg.compartment).map(String::as_str).or(cfg.default_pack.as_deref());
    let (catalog, active_id) = discover_packs(cfg.pack.clone(), cfg.packs_dir.as_deref(), preferred)?;
    let active_summary = catalog.iter().find(|e| e.id() == active_id).map(|e| e.summary().clone()).unwrap_or_else(CharacterSummary::default_builtin);

    let initial_state = if cfg.offline {
        reduce_snapshot(&SnapshotInput {
            compartment: &cfg.compartment,
            locale: cfg.locale,
            pack: &active_summary,
            queue_items: &[],
            hold_items: &[],
            work_items: &[],
            session_items: &[],
            desk_thinking: false,
            at_unix: cpt_client::now_unix(),
        })?
    } else {
        let cpt = cfg.cpt_exe.as_deref().ok_or("missing cpt binary")?;
        let root = cfg.root.as_deref().ok_or("missing managed root")?;
        fetch_compartment_snapshot(cpt, root, &cfg.compartment, cfg.locale, &active_summary)?
    };

    let init_locale = cfg.locale;
    Ok(Arc::new(SharedState {
        cfg,
        catalog: Mutex::new(catalog),
        active_pack: Mutex::new(active_id),
        engine: Mutex::new(FusionEngine::new(initial_state)),
        locale: Mutex::new(init_locale),
        subscribers: Mutex::new(Vec::new()),
        next_sub_id: AtomicU64::new(1),
        active_conns: AtomicUsize::new(0),
        turn_busy: AtomicBool::new(false),
    }))
}

pub fn build_server(cfg: ServerConfig) -> Result<Server, String> {
    let port_cfg = cfg.port;
    let state = build_shared_state(cfg)?;
    let listener = cpt_client::http::listen(port_cfg).map_err(|e| format!("bind 127.0.0.1:{port_cfg}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = cpt_client::random_hex(24)?;
    Ok(Server { listener, port, key, state })
}

struct ConnGuard {
    state: Arc<SharedState>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.state.active_conns.fetch_sub(1, Ordering::Relaxed);
    }
}

pub fn run_server(server: Server, voice_stdin: bool) -> Result<(), String> {
    let state = server.state.clone();
    if !state.cfg.offline {
        let poller = state.clone();
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(3));
            let (comp, loc, pack_id) = {
                let eng = poller.engine.lock().unwrap_or_else(|e| e.into_inner());
                let loc = *poller.locale.lock().unwrap_or_else(|e| e.into_inner());
                let pid = poller.active_pack.lock().unwrap_or_else(|e| e.into_inner()).clone();
                (eng.base().compartment.clone(), loc, pid)
            };
            if let Ok(next) = poller.refresh_compartment(&comp, loc) {
                let mut eng = poller.engine.lock().unwrap_or_else(|e| e.into_inner());
                let cur_loc = *poller.locale.lock().unwrap_or_else(|e| e.into_inner());
                let cur_pack = poller.active_pack.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if eng.base().compartment != comp || cur_loc != loc || cur_pack != pack_id {
                    continue;
                }
                let changed = eng.base().phase != next.phase || eng.base().counts != next.counts || eng.base().caption != next.caption;
                if changed {
                    let st_v = serde_json::to_value(&next).ok();
                    let ev = eng.update_base(next, 0);
                    let ev_v = serde_json::to_value(&ev).ok();
                    drop(eng);
                    if let Some(v) = st_v {
                        poller.broadcast(&v);
                    }
                    if let Some(v) = ev_v {
                        poller.broadcast(&v);
                    }
                }
            }
        });
    }

    if voice_stdin {
        let feeder = state.clone();
        thread::spawn(move || {
            let mut stdin = BufReader::new(std::io::stdin().lock());
            while let Ok(Some(line)) = cpt_client::files::read_line_at_most(&mut stdin, 64 * 1024) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(cue) = serde_json::from_str::<Value>(trimmed) {
                    let ev_opt = feeder.engine.lock().unwrap_or_else(|e| e.into_inner()).accept_voice_presentation(&cue);
                    if let Some(ev) = ev_opt {
                        if let Ok(v) = serde_json::to_value(&ev) {
                            feeder.broadcast(&v);
                        }
                    }
                }
            }
        });
    }

    for incoming in server.listener.incoming() {
        let Ok(stream) = incoming else { continue };
        if server.state.active_conns.load(Ordering::Relaxed) >= MAX_ACTIVE_CONNS {
            drop(stream);
            continue;
        }
        server.state.active_conns.fetch_add(1, Ordering::Relaxed);
        let guard = ConnGuard { state: server.state.clone() };
        let key = server.key.clone();
        let port = server.port;
        if let Err(err) = thread::Builder::new().name("companion-http".into()).spawn(move || {
            let _guard = guard;
            handle_connection(stream, &_guard.state, &key, port);
        }) {
            eprintln!("cpt-companion: spawn connection thread failed: {err}");
        }
    }
    Ok(())
}

/// Route one non-SSE HTTP request through the host/origin/auth guards (testable without sockets).
pub fn handle(req: &Request, state: &SharedState, key: &str, port: u16) -> Response {
    if let Err(resp) = check_loopback_origin(req, port) {
        return resp;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => return Response { status: 200, content_type: "text/html; charset=utf-8", body: INDEX_HTML.as_bytes().to_vec(), csp: CSP },
        ("GET", "/app.css") => return Response { status: 200, content_type: "text/css; charset=utf-8", body: APP_CSS.as_bytes().to_vec(), csp: CSP },
        ("GET", "/app.js") => {
            return Response { status: 200, content_type: "application/javascript; charset=utf-8", body: APP_JS.as_bytes().to_vec(), csp: CSP }
        }
        ("GET", "/companion-client.mjs") => {
            return Response { status: 200, content_type: "application/javascript; charset=utf-8", body: CLIENT_MJS.as_bytes().to_vec(), csp: CSP };
        }
        ("GET", "/renderers.mjs") => {
            return Response { status: 200, content_type: "application/javascript; charset=utf-8", body: RENDERERS_MJS.as_bytes().to_vec(), csp: CSP };
        }
        ("GET", "/renderer-plugin.mjs") => {
            let Some(path) = state.cfg.renderer_plugin.as_deref() else {
                return err_json(404, "renderer plugin is not configured");
            };
            if let Err(e) = validate_renderer_plugin_path(path) {
                return err_json(500, e);
            }
            return match cpt_client::files::read_file_at_most(path, MAX_PLUGIN_BYTES) {
                Ok(body) => Response { status: 200, content_type: "application/javascript; charset=utf-8", body, csp: CSP },
                Err(e) => err_json(500, format!("renderer plugin read failed: {e}")),
            };
        }
        _ => {}
    }

    if !has_key(req, key) {
        return err_json(401, "missing or invalid X-Cpt-Companion key");
    }

    dispatch_api(req, state)
}

fn handle_connection(mut stream: TcpStream, state: &SharedState, key: &str, port: u16) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    // Before the body: this page's own request, and for anything that sends one, the key.
    let permitted = |req: &Request| {
        check_loopback_origin(req, port)?;
        if req.method != "GET" && !has_key(req, key) {
            return Err(err_json(401, "missing or invalid X-Cpt-Companion key"));
        }
        Ok(())
    };
    let req = match read_http_request(&mut stream, &permitted) {
        Ok(r) => r,
        Err(resp) => {
            let _ = write_http_response(&mut stream, &resp);
            return;
        }
    };

    if req.method == "GET" && req.path == "/api/events" {
        if !has_key(&req, key) {
            let _ = write_http_response(&mut stream, &err_json(401, "missing or invalid X-Cpt-Companion key"));
            return;
        }
        serve_sse(stream, state);
        return;
    }

    let resp = handle(&req, state, key, port);
    let _ = write_http_response(&mut stream, &resp);
}

fn dispatch_api(req: &Request, state: &SharedState) -> Response {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/info") => ok_json(state.info_json()),
        ("GET", path) if path.starts_with("/api/pack/asset/") => {
            let key = &path["/api/pack/asset/".len()..];
            if key.is_empty() || key.contains('/') || key.contains('.') {
                return err_json(400, "invalid asset key");
            }
            serve_pack_asset(state, key)
        }
        ("POST", "/api/pack") => handle_switch_pack(req, state),
        ("POST", "/api/packs/reload") => handle_reload_packs(state),
        ("GET", "/api/state") => {
            let (comp, loc, pack_id) = {
                let eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
                let pid = state.active_pack.lock().unwrap_or_else(|e| e.into_inner()).clone();
                (eng.base().compartment.clone(), loc, pid)
            };
            match state.refresh_compartment(&comp, loc) {
                Ok(st) => {
                    let mut eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                    let cur_loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
                    let cur_pack = state.active_pack.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let returned = if eng.base().compartment == comp && cur_loc == loc && cur_pack == pack_id {
                        let _ = eng.update_base(st.clone(), 0);
                        st
                    } else {
                        eng.base().clone()
                    };
                    ok_json(serde_json::to_value(returned).unwrap_or(Value::Null))
                }
                Err(e) => err_json(500, e),
            }
        }
        ("GET", "/api/snapshot-event") => {
            let ev = state.engine.lock().unwrap_or_else(|e| e.into_inner()).emit_snapshot(0);
            ok_json(serde_json::to_value(ev).unwrap_or(Value::Null))
        }
        ("POST", "/api/compartment") => handle_switch_compartment(req, state),
        ("POST", "/api/locale") => handle_switch_locale(req, state),
        ("POST", "/api/interrupt") => {
            let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
            let caption = if loc.is_en() { "Interrupted." } else { "発話を中断しました。" };
            let ev = state.engine.lock().unwrap_or_else(|e| e.into_inner()).interrupt(0, Some(caption.into()));
            let ev_v = serde_json::to_value(&ev).unwrap_or(Value::Null);
            state.broadcast(&ev_v);
            ok_json(ev_v)
        }
        ("POST", "/api/demo-speak") => {
            let wav = synthesize_demo_wav();
            let events = match state.engine.lock().unwrap_or_else(|e| e.into_inner()).wav_to_events(&wav, 40) {
                Ok(e) => e,
                Err(err) => return err_json(400, err),
            };
            ok_json(json!({ "wav_base64": encode_base64(&wav), "events": events }))
        }
        ("POST", "/api/lipsync-wav") => match state.engine.lock().unwrap_or_else(|e| e.into_inner()).wav_to_events(&req.body, 40) {
            Ok(events) => ok_json(json!({ "events": events })),
            Err(err) => err_json(400, err),
        },
        ("POST", "/api/voice") => handle_voice(req, state),
        ("POST", "/api/say") => handle_say(req, state),
        _ => err_json(404, "not found"),
    }
}

fn handle_switch_compartment(req: &Request, state: &SharedState) -> Response {
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
        return err_json(400, "invalid JSON");
    };
    let Some(comp) = v["compartment"].as_str() else {
        return err_json(400, "missing compartment");
    };
    if let Err(e) = cpt_client::name::check("compartment", comp) {
        return err_json(400, e);
    }

    let prev_pack = state.active_entry().id().to_owned();
    let target_pack = state.cfg.compartment_packs.get(comp).map(String::as_str).or(state.cfg.default_pack.as_deref());
    if let Some(pid) = target_pack {
        if pid != prev_pack {
            if let Err(e) = state.select_pack_if_available(pid) {
                return err_json(500, e);
            }
        }
    }

    let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
    match state.refresh_compartment(comp, loc) {
        Ok(st) => {
            let ev = state.engine.lock().unwrap_or_else(|e| e.into_inner()).update_base(st.clone(), 0);
            let st_v = serde_json::to_value(&st).unwrap_or(Value::Null);
            let ev_v = serde_json::to_value(&ev).unwrap_or(Value::Null);
            state.broadcast(&st_v);
            state.broadcast(&ev_v);
            ok_json(json!({ "info": state.info_json(), "state": st_v, "event": ev_v }))
        }
        Err(e) => {
            let _ = state.select_pack_if_available(&prev_pack);
            err_json(400, e)
        }
    }
}

fn handle_switch_locale(req: &Request, state: &SharedState) -> Response {
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
        return err_json(400, "invalid JSON");
    };
    let Some(raw) = v["locale"].as_str() else {
        return err_json(400, "missing locale");
    };
    let loc = match Locale::parse(raw) {
        Ok(l) => l,
        Err(e) => return err_json(400, e),
    };
    *state.locale.lock().unwrap_or_else(|e| e.into_inner()) = loc;
    let comp = state.engine.lock().unwrap_or_else(|e| e.into_inner()).base().compartment.clone();
    match state.refresh_compartment(&comp, loc) {
        Ok(st) => {
            let ev = state.engine.lock().unwrap_or_else(|e| e.into_inner()).update_base(st.clone(), 0);
            let st_v = serde_json::to_value(&st).unwrap_or(Value::Null);
            let ev_v = serde_json::to_value(&ev).unwrap_or(Value::Null);
            state.broadcast(&st_v);
            state.broadcast(&ev_v);
            ok_json(st_v)
        }
        Err(e) => err_json(500, e),
    }
}

fn handle_switch_pack(req: &Request, state: &SharedState) -> Response {
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
        return err_json(400, "invalid JSON");
    };
    let Some(pack_id) = v["pack_id"].as_str() else {
        return err_json(400, "missing pack_id");
    };
    match state.select_pack_if_available(pack_id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_json(404, format!("unknown pack_id {pack_id:?}")),
        Err(e) => return err_json(500, e),
    }

    let (comp, loc) = {
        let eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
        (eng.base().compartment.clone(), loc)
    };
    match state.refresh_compartment(&comp, loc) {
        Ok(st) => {
            let ev = state.engine.lock().unwrap_or_else(|e| e.into_inner()).update_base(st.clone(), 0);
            let st_v = serde_json::to_value(&st).unwrap_or(Value::Null);
            let ev_v = serde_json::to_value(&ev).unwrap_or(Value::Null);
            state.broadcast(&st_v);
            state.broadcast(&ev_v);
            ok_json(json!({ "info": state.info_json(), "state": st_v, "event": ev_v }))
        }
        Err(e) => err_json(500, e),
    }
}

fn handle_reload_packs(state: &SharedState) -> Response {
    let explicit = match state.cfg.pack.as_ref() {
        Some((root, fallback)) => match load_and_verify(root) {
            Ok(fresh) => Some((root.clone(), fresh)),
            Err(_) => Some((root.clone(), fallback.clone())),
        },
        None => None,
    };
    let current_id = state.active_pack.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (catalog, next_id) = match discover_packs(explicit, state.cfg.packs_dir.as_deref(), Some(&current_id)) {
        Ok(pair) => pair,
        Err(e) => return err_json(500, e),
    };
    *state.catalog.lock().unwrap_or_else(|e| e.into_inner()) = catalog;
    *state.active_pack.lock().unwrap_or_else(|e| e.into_inner()) = next_id;

    let (comp, loc) = {
        let eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
        (eng.base().compartment.clone(), loc)
    };
    match state.refresh_compartment(&comp, loc) {
        Ok(st) => {
            let ev = state.engine.lock().unwrap_or_else(|e| e.into_inner()).update_base(st.clone(), 0);
            let st_v = serde_json::to_value(&st).unwrap_or(Value::Null);
            let ev_v = serde_json::to_value(&ev).unwrap_or(Value::Null);
            state.broadcast(&st_v);
            state.broadcast(&ev_v);
            ok_json(json!({ "info": state.info_json(), "state": st_v, "event": ev_v }))
        }
        Err(e) => err_json(500, e),
    }
}
