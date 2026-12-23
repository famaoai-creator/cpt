//! `cpt-playground --settings <cpt> panel`: camera & Playground control panel (`cpt.panel/1`)
//! for `cpt-console`. Reads one `cpt.panel-request/1` from stdin and outputs `cpt.panel/1`.
//!
//! Host-side camera only: the browser never opens `getUserMedia`; Console keeps
//! `Permissions-Policy: camera=()`.
//!
//! * Person-gated setup actions (`select`, `probe --device`, `start`) are emitted as `person`
//!   actions so Console executes them with `CPT_CONSOLE_GRANT`.
//! * Operational actions (`capture`, `snapshot`, `stop`, `done`, `record`, `handoff`) run as
//!   `program` actions inside the compartment's resolved `media.toml` folder.

use super::compartments::{configured_compartments, resolve_media_folder};
use super::{Cpt, Result};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const MAX_REQUEST_BYTES: u64 = 256 * 1024;
const DEFAULT_RECORD_SECONDS: u32 = 30;
const MAX_RECORD_SECONDS: u32 = 3600;
const MAX_EVIDENCE_CARDS: usize = 16;
const MAX_EVIDENCE_WORKERS: usize = 4;

fn ja(req: &Value) -> bool {
    req["locale"].as_str() != Some("en")
}

fn t<'a>(req: &Value, ja_text: &'a str, en: &'a str) -> &'a str {
    if ja(req) {
        ja_text
    } else {
        en
    }
}

fn program_action(panel: &str, label: &str, name: String, fields: Value, confirm: Option<String>, tone: &str) -> Value {
    let mut a = json!({ "kind": "program", "panel": panel, "label": label, "name": name, "tone": tone });
    if fields.as_array().is_some_and(|f| !f.is_empty()) {
        a["fields"] = fields;
    }
    if let Some(c) = confirm {
        a["confirm"] = json!(c);
    }
    a
}

fn person_action(label: &str, argv: Vec<String>, compartment: &str, fields: Value, confirm: Option<String>, tone: &str) -> Value {
    let mut a = json!({ "kind": "person", "label": label, "argv": argv, "compartment": compartment, "tone": tone });
    if fields.as_array().is_some_and(|f| !f.is_empty()) {
        a["fields"] = fields;
    }
    if let Some(c) = confirm {
        a["confirm"] = json!(c);
    }
    a
}

/// Normalize an event ID into a valid Playground session name (`cam-...`, lowercase `a-z0-9-`,
/// max 63 chars, satisfying `cpt_client::name::ok`). Adds a short SHA-256 suffix whenever the
/// ID had to be transformed or truncated to prevent collisions.
fn handoff_session_name(event: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in event.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            slug.push(lower);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    let exact = format!("cam-{event}");
    if exact.len() <= 63 && slug == event && cpt_client::name::ok(&exact) {
        return exact;
    }
    let hash = cpt_client::sha256_hex(event.as_bytes());
    let suffix = &hash[..8];
    let prefix = "cam-";
    let max_slug = 63usize.saturating_sub(prefix.len() + 1 + suffix.len());
    let trimmed = slug.chars().take(max_slug).collect::<String>();
    let trimmed = trimmed.trim_end_matches('-');
    if trimmed.is_empty() {
        format!("{prefix}{suffix}")
    } else {
        format!("{prefix}{trimmed}-{suffix}")
    }
}

/// Parse recording duration strictly: empty/omitted defaults to 30s; invalid values error.
fn parse_record_seconds(raw: Option<&str>) -> Result<u32> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(DEFAULT_RECORD_SECONDS);
    };
    let n: u32 = s.parse().map_err(|_| format!("seconds must be an integer from 1 to {MAX_RECORD_SECONDS} (got {s:?})"))?;
    if !(1..=MAX_RECORD_SECONDS).contains(&n) {
        return Err(format!("seconds must be between 1 and {MAX_RECORD_SECONDS} (got {n})").into());
    }
    Ok(n)
}

fn format_capture_outcome(req: &Value, event: &str, v: &Value) -> String {
    let status = v["status"].as_str().unwrap_or("ok");
    match status {
        "recorded" => {
            let file = v["path"].as_str().and_then(|p| Path::new(p).file_name()).and_then(|n| n.to_str()).unwrap_or("");
            let dims = match (v["width"].as_u64(), v["height"].as_u64()) {
                (Some(w), Some(h)) => format!(" {w}x{h}"),
                _ => String::new(),
            };
            let slot = v["slot"].as_i64().map(|s| format!(" (slot {s})")).unwrap_or_default();
            if file.is_empty() {
                format!("{event}: recorded{dims}{slot}")
            } else {
                format!("{event}: {file}{dims}{slot}")
            }
        }
        "unchanged" => {
            let same = v["same_as_slot"].as_i64().map(|s| s.to_string()).unwrap_or_else(|| "?".into());
            if ja(req) {
                format!("{event}: 変化なし（slot {same} と同一のためスキップ）")
            } else {
                format!("{event}: unchanged (same as slot {same})")
            }
        }
        "busy" => {
            let holder = v["holder"].as_str().unwrap_or(t(req, "不明なプロセス", "another process"));
            if ja(req) {
                format!("{event}: カメラ使用中（{holder}）")
            } else {
                format!("{event}: camera busy ({holder})")
            }
        }
        "already-present" | "already-taken" => {
            if ja(req) {
                format!("{event}: このスロットは取得済みです（{status}）")
            } else {
                format!("{event}: already captured for this slot ({status})")
            }
        }
        other => format!("{event}: {other}"),
    }
}

fn go_action(label: &str, layout: &str, file: &str) -> Value {
    json!({ "kind": "go", "label": label, "layout": layout, "filter": { "file": file } })
}

fn missing_media_panel(req: &Value, err_msg: &str) -> Value {
    let mut actions = vec![
        go_action(t(req, "機器設定フォームを開く", "Open device settings form"), "settings:devices", "ext/media.toml"),
        go_action(t(req, "ext/media.toml を開く", "Open ext/media.toml"), "settings:operator", "ext/media.toml"),
    ];
    if err_msg.contains("cpt ext accept") {
        actions.push(json!({
            "kind": "person",
            "label": t(req, "設定を承認する", "Accept pending settings"),
            "argv": ["ext", "accept"],
            "tone": "warn",
        }));
    }
    json!({
        "schema": "cpt.panel/1",
        "title": t(req, "カメラ・Playground", "Camera & Playground"),
        "hint": format!("{}{err_msg}", t(req, "media.toml を読めません。設定 › 音声・機器 で作成し cpt ext accept してください。\n", "Cannot read media.toml. Configure it in Settings › Voice & devices and run cpt ext accept.\n")),
        "actions": actions,
        "view": { "type": "list", "items": [], "empty": t(req, "カメラ設定が未登録です", "No camera settings registered") },
    })
}

#[derive(Clone)]
struct EvidenceCandidate {
    event: String,
    badge: String,
    ended_at: i64,
}

fn select_evidence_candidates(adhoc: &[Value], recent_grants: &[Value], req: &Value) -> (Vec<EvidenceCandidate>, usize) {
    let mut all = Vec::new();
    for r in adhoc {
        if r["running"] == true {
            continue;
        }
        let Some(ev) = r["event"].as_str() else { continue };
        all.push(EvidenceCandidate { event: ev.to_owned(), badge: t(req, "その場", "ad hoc").to_owned(), ended_at: r["until"].as_i64().unwrap_or(0) });
    }
    for g in recent_grants {
        let Some(ev) = g["event"].as_str() else { continue };
        let badge = if g["stopped"] == true { t(req, "停止済", "stopped") } else { t(req, "終了済", "ended") };
        all.push(EvidenceCandidate { event: ev.to_owned(), badge: badge.to_owned(), ended_at: g["end_unix"].as_i64().unwrap_or(0) });
    }
    all.sort_by(|a, b| b.ended_at.cmp(&a.ended_at).then_with(|| a.event.cmp(&b.event)));
    let omitted = all.len().saturating_sub(MAX_EVIDENCE_CARDS);
    all.truncate(MAX_EVIDENCE_CARDS);
    (all, omitted)
}

fn fetch_evidence_counts(scoped: &Cpt, candidates: &[EvidenceCandidate]) -> Vec<(usize, usize)> {
    let mut out = vec![(0, 0); candidates.len()];
    if candidates.is_empty() {
        return out;
    }
    let chunk_size = MAX_EVIDENCE_WORKERS.max(1);
    for (chunk, out_chunk) in candidates.chunks(chunk_size).zip(out.chunks_mut(chunk_size)) {
        std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|c| {
                    let ev = c.event.as_str();
                    s.spawn(move || {
                        scoped
                            .call_bounded(&["capture-camera", "evidence", ev], "cpt.capture-camera/1", 1024 * 1024)
                            .ok()
                            .and_then(|res| {
                                let arr = res.value["artifacts"].as_array()?;
                                let total = arr.len();
                                let verified = arr.iter().filter(|a| a["status"] == "verified").count();
                                Some((total, verified))
                            })
                            .unwrap_or((0, 0))
                    })
                })
                .collect();
            for (slot, handle) in out_chunk.iter_mut().zip(handles) {
                *slot = handle.join().unwrap_or((0, 0));
            }
        });
    }
    out
}

fn build_evidence_card(panel_name: &str, req: &Value, comp: &str, ev: &str, source_label: &str, total: usize, verified: usize) -> Value {
    let default_artifact = format!("work/playground-{}.md", handoff_session_name(ev));
    json!({
        "key": format!("cam-ev-{comp}-{ev}"),
        "title": ev,
        "subtitle": format!("{}: {verified}/{total}", t(req, "検証済み証跡", "Verified artifacts")),
        "tone": if total > 0 && verified == total { "ok" } else { "muted" },
        "badges": [comp, source_label, format!("{verified}/{total}")],
        "compartment": comp,
        "actions": [program_action(
            panel_name,
            t(req, "Work に引き継ぐ", "Handoff to Work"),
            format!("handoff:{comp}:{ev}"),
            json!([{
                "name": "artifact",
                "label": t(req, "成果物パス (work/...)", "Artifact path (work/...)"),
                "kind": "text",
                "hint": default_artifact,
            }]),
            None,
            "info",
        )],
    })
}

fn read_diagnostic_snippet(path: &Path) -> String {
    let Ok(f) = std::fs::File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = f.take(1024).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    for line in text.lines().rev() {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            if v["schema"] == "cpt.error/1" {
                if let Some(msg) = v["error"].as_str() {
                    return msg.trim().to_owned();
                }
            }
        }
    }
    text.trim().to_owned()
}

fn spawn_record_bg(scoped: &Cpt, req: &Value, compartment: &str, event: &str, seconds: u32) -> Result<()> {
    // Pre-check lock status so the user gets an immediate busy message instead of a silent failure.
    if let Ok(st) = scoped.call_bounded(&["capture-camera", "status", event], "cpt.capture-camera/1", 256 * 1024) {
        if st.held {
            if let Some(holder) = st.value["camera_lock_holder"].as_str() {
                return Err(if ja(req) { format!("カメラは {holder} が使用中です") } else { format!("camera is busy ({holder})") }.into());
            }
        }
    }
    let exe = std::env::current_exe()?;
    let args: Vec<String> = std::env::args().collect();
    let cpt = args.iter().position(|a| a == "--settings").and_then(|i| args.get(i + 1)).ok_or("missing --settings <cpt> for background recording")?;
    let nonce = cpt_client::random_hex(6)?;
    let err_path = std::env::temp_dir().join(format!("cpt-cam-rec-{}-{nonce}.err", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let err_file = opts.open(&err_path)?;

    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--settings", cpt.as_str(), "--compartment", compartment, "capture-camera", "record", event, "--seconds", &seconds.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(err_file));
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&err_path);
            return Err(e.into());
        }
    };
    std::thread::sleep(Duration::from_millis(150));
    match child.try_wait() {
        Ok(Some(status)) if !status.success() => {
            let detail = read_diagnostic_snippet(&err_path);
            let _ = std::fs::remove_file(&err_path);
            if detail.is_empty() {
                Err(format!("recording exited immediately ({status})").into())
            } else {
                Err(detail.into())
            }
        }
        Ok(Some(_)) => {
            let _ = std::fs::remove_file(&err_path);
            Ok(())
        }
        Ok(None) => {
            let _ = std::fs::remove_file(&err_path);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&err_path);
            Err(e.into())
        }
    }
}

fn discover_camera_selectors(scoped: &Cpt) -> Vec<String> {
    scoped
        .call_bounded(&["capture-camera", "devices"], "cpt.capture-camera/1", 256 * 1024)
        .ok()
        .filter(|r| r.held)
        .and_then(|r| r.value["items"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|item| item["selector"].as_str().map(str::to_owned))
        .collect()
}

fn selector_field(req: &Value, name: &str, flag: Option<&str>, selectors: &[String]) -> Value {
    let mut f = if selectors.is_empty() {
        json!({
            "name": name,
            "label": t(req, "セレクター（uid:… / label:…）", "Selector (uid:… / label:…)"),
            "kind": "text",
            "required": true,
        })
    } else {
        json!({
            "name": name,
            "label": t(req, "カメラを選択", "Choose camera"),
            "kind": "choice",
            "options": selectors,
            "required": true,
        })
    };
    if let Some(fl) = flag {
        f["flag"] = json!(fl);
    }
    f
}

fn run_action(base: &Cpt, media: &Value, req: &Value, name: &str, input: &Value) -> Result<String> {
    let parts: Vec<&str> = name.split(':').collect();
    let (verb, comp, event) = match parts.as_slice() {
        [verb, comp, event] => (*verb, *comp, *event),
        _ => return Err(format!("unknown panel action {name:?}").into()),
    };
    cpt_client::name::check("a compartment", comp)?;
    if !cpt_client::name::id_ok(event) {
        return Err(format!("invalid event id {event:?}").into());
    }
    let folder = resolve_media_folder(base, media, Some(comp))?;
    let scoped = base.clone().in_dir(&folder);
    match verb {
        "capture" => {
            let r = scoped.call_bounded(&["capture-camera", "capture", event], "cpt.capture-camera/1", 1024 * 1024)?;
            Ok(format_capture_outcome(req, event, &r.value))
        }
        "snapshot" => {
            let r = scoped.call_bounded(&["capture-camera", "snapshot", event], "cpt.capture-camera/1", 1024 * 1024)?;
            Ok(format_capture_outcome(req, event, &r.value))
        }
        "stop" => {
            let r = scoped.call_bounded(&["capture-camera", "stop", event], "cpt.capture-camera/1", 1024 * 1024)?;
            Ok(format!("{}: {}", event, r.value["status"].as_str().unwrap_or("stopped")))
        }
        "done" => {
            let r = scoped.call_bounded(&["capture-camera", "done", event], "cpt.capture-camera/1", 1024 * 1024)?;
            Ok(format!("{}: {}", event, r.value["status"].as_str().unwrap_or("done")))
        }
        "record" => {
            let secs = parse_record_seconds(input["seconds"].as_str())?;
            spawn_record_bg(&scoped, req, comp, event, secs)?;
            Ok(if ja(req) {
                format!("{event}: 最大 {secs} 秒の録画を開始しました（「停止」でいつでも止められます）")
            } else {
                format!("{event}: started recording up to {secs}s (press Stop anytime)")
            })
        }
        "handoff" => {
            let default_session = handoff_session_name(event);
            let default_artifact = format!("work/playground-{default_session}.md");
            let artifact = input["artifact"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&default_artifact);
            let session = input["session"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&default_session);
            let scope = super::Scope::read(&scoped)?;
            let store = scope.store(&scoped);
            let key = super::session_key(session)?;
            let step = super::Step { operation: super::Operation::CameraEvidence, input: Some(event.to_owned()) };
            let prior = store.get(&key)?;
            let already_has_step = prior
                .value
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|r| r["step"]["operation"] == "camera-evidence" && r["step"]["input"].as_str() == Some(event)));
            if !already_has_step {
                let result_sha = super::digest(&step.run(&scoped, &scope)?)?;
                super::append(&store, &key, super::Recorded { step, result_sha256: Some(result_sha) }, prior)?;
            }
            let records: Vec<super::Recorded> = serde_json::from_value(store.get(&key)?.value.ok_or("session missing")?)?;
            let report = super::receipt(&scope, session, &records)?;
            let sha = report["sha256"].as_str().ok_or("missing draft sha256")?;
            let out = super::handoff(&scoped, &scope, &report["draft"], sha, artifact, Some(event))?;
            let work = out["work"]["work"].as_str().unwrap_or_default();
            Ok(if ja(req) { format!("Work {work} を開きました（証跡: {event}）") } else { format!("Opened Work {work} (evidence: {event})") })
        }
        _ => Err(format!("unknown panel action {name:?}").into()),
    }
}

fn build_grant_card(panel_name: &str, req: &Value, comp: &str, g: &Value, snapshot_on: bool, selectors: &[String]) -> Option<Value> {
    let ev = g["event"].as_str()?;
    let active = g["active"] == true;
    let video = g["camera_video"] == true;
    let rem = g["remaining_seconds"].as_i64().unwrap_or(0);
    let starts_in = g["starts_in_seconds"].as_i64().unwrap_or(0);
    let mut acts = Vec::new();
    if active {
        acts.push(program_action(panel_name, t(req, "1枚撮る", "Capture"), format!("capture:{comp}:{ev}"), json!([]), None, "ok"));
    }
    acts.push(person_action(
        t(req, "カメラを選ぶ", "Select camera"),
        vec!["capture-camera".into(), "select".into(), ev.into()],
        comp,
        json!([selector_field(req, "selector", None, selectors)]),
        None,
        "info",
    ));
    if active && snapshot_on {
        acts.push(program_action(panel_name, t(req, "定点スナップ", "Snapshot"), format!("snapshot:{comp}:{ev}"), json!([]), None, "info"));
    }
    if active && video {
        acts.push(program_action(
            panel_name,
            t(req, "録画開始", "Record"),
            format!("record:{comp}:{ev}"),
            json!([{ "name": "seconds", "label": t(req, "秒数", "Seconds"), "kind": "text", "hint": "1..3600 (default 30)" }]),
            None,
            "warn",
        ));
    }
    acts.push(program_action(panel_name, t(req, "停止", "Stop"), format!("stop:{comp}:{ev}"), json!([]), None, "bad"));
    if active {
        acts.push(program_action(panel_name, t(req, "終了", "Done"), format!("done:{comp}:{ev}"), json!([]), None, "muted"));
    }
    let subtitle = if active { format!("{}: {rem}s", t(req, "残り", "Remaining")) } else { format!("{}: {starts_in}s", t(req, "開始まで", "Starts in")) };
    Some(json!({
        "key": format!("cam-grant-{comp}-{ev}"),
        "title": ev,
        "subtitle": subtitle,
        "tone": if active { "ok" } else { "info" },
        "badges": [comp, if video { t(req, "静止画+動画", "still+video") } else { t(req, "静止画", "still") }],
        "compartment": comp,
        "actions": acts,
    }))
}

pub(crate) fn render(base: &Cpt, req: &Value) -> Value {
    let panel_name = req["panel"].as_str().unwrap_or("playground").to_owned();
    let media = match base.extension_settings("media") {
        Ok(m) => m,
        Err(e) => return missing_media_panel(req, &e.to_string()),
    };
    let mut notice = None;
    if let Some(action) = req.get("action").filter(|a| !a.is_null()) {
        let name = action["name"].as_str().unwrap_or_default();
        notice = Some(match run_action(base, &media, req, name, &action["input"]) {
            Ok(msg) => msg,
            Err(e) => format!("{}{e}", t(req, "できませんでした：", "Not done: ")),
        });
    }
    let filter_comp = req["compartment"].as_str().filter(|s| !s.is_empty());
    let comps: Vec<(String, String)> = configured_compartments(base, &media).into_iter().filter(|(c, _)| filter_comp.is_none_or(|f| f == c)).collect();
    let lanes = [
        ("ready", t(req, "待機・設定", "Ready"), "info"),
        ("active", t(req, "撮影・録画中", "Active"), "ok"),
        ("evidence", t(req, "証跡・引き継ぎ", "Evidence"), "muted"),
    ];
    let mut by_lane: Vec<Vec<Value>> = vec![Vec::new(); 3];
    let mut hints: Vec<String> = notice.into_iter().collect();
    let mut lock_seen: Option<String> = None;
    let mut cached_selectors: Option<Vec<String>> = None;

    for (comp, folder) in &comps {
        let scoped = base.clone().in_dir(folder);
        let status = match scoped.call_bounded(&["capture-camera", "status"], "cpt.capture-camera/1", 1024 * 1024) {
            Ok(r) if r.held => r.value,
            Ok(_) => {
                hints.push(format!("{comp}: {}", t(req, "カメラ状態を取得できませんでした", "could not read camera status")));
                continue;
            }
            Err(e) => {
                hints.push(format!("{comp}: {e}"));
                continue;
            }
        };
        if lock_seen.is_none() {
            lock_seen = status["camera_lock_holder"].as_str().map(str::to_owned);
        }
        let default_cam = status["default_camera"].as_str().unwrap_or(t(req, "未設定", "unset"));
        let preset = status["video_preset"].as_str().unwrap_or("720p");
        let vfps = status["video_fps"].as_i64().unwrap_or(15);
        let adhoc_min = status["adhoc_camera_minutes"].as_i64();
        let adhoc_video = status["adhoc_camera_video"] == true;
        let snapshot_on = status["camera_snapshot"].is_object();

        // Physical cameras are machine-wide: query once per render and reuse across compartments.
        let selectors = cached_selectors.get_or_insert_with(|| discover_camera_selectors(&scoped)).clone();
        let mut ready_actions = Vec::new();
        if let Some(max_min) = adhoc_min {
            let start_fields = json!([
                { "name": "event", "label": t(req, "イベント ID", "Event ID"), "kind": "text", "required": true },
                { "name": "minutes", "label": t(req, "時間（分）", "Minutes"), "kind": "text", "flag": "--minutes", "hint": format!("1..{max_min}") },
            ]);
            ready_actions.push(person_action(
                t(req, "その場カメラ開始", "Start camera session"),
                vec!["capture-camera".into(), "start".into()],
                comp,
                start_fields.clone(),
                None,
                "ok",
            ));
            if adhoc_video {
                ready_actions.push(person_action(
                    t(req, "録画付きセッション開始", "Start video session"),
                    vec!["capture-camera".into(), "start".into(), "--video".into()],
                    comp,
                    start_fields,
                    Some(t(req, "このセッションでは動画録画を許可します。開始しますか？", "This session allows video recording. Start?").into()),
                    "warn",
                ));
            }
        }
        ready_actions.push(person_action(
            t(req, "機器テスト（保存なし）", "Probe device"),
            vec!["capture-camera".into(), "probe".into()],
            comp,
            json!([selector_field(req, "device", Some("--device"), &selectors)]),
            None,
            "info",
        ));
        if !status["default_camera"].is_string() {
            ready_actions.push(go_action(t(req, "既定カメラを設定", "Set default camera"), "settings:devices", "ext/media.toml"));
        }

        let mut badges = vec![comp.clone(), format!("{preset}/{vfps}fps")];
        if adhoc_video {
            badges.push(t(req, "動画OK", "video").into());
        }
        if snapshot_on {
            badges.push(t(req, "定点撮影OK", "snapshot").into());
        }
        by_lane[0].push(json!({
            "key": format!("cam-ready-{comp}"),
            "title": format!("{comp} · {default_cam}"),
            "subtitle": format!("{}: {folder}", t(req, "フォルダー", "Folder")),
            "tone": if status["default_camera"].is_string() { "ok" } else { "warn" },
            "badges": badges,
            "compartment": comp,
            "actions": ready_actions,
        }));

        // Active / upcoming grants
        for g in status["active_grants"].as_array().into_iter().flatten() {
            if let Some(card) = build_grant_card(&panel_name, req, comp, g, snapshot_on, &selectors) {
                by_lane[1].push(card);
            }
        }

        // Ad hoc camera sessions (running -> active lane)
        for r in status["adhoc_recordings"].as_array().into_iter().flatten() {
            let Some(ev) = r["event"].as_str() else { continue };
            if r["running"] != true {
                continue;
            }
            let video = r["video"] == true;
            let mut acts = vec![
                program_action(&panel_name, t(req, "1枚撮る", "Capture"), format!("capture:{comp}:{ev}"), json!([]), None, "ok"),
                person_action(
                    t(req, "カメラを選ぶ", "Select camera"),
                    vec!["capture-camera".into(), "select".into(), ev.into()],
                    comp,
                    json!([selector_field(req, "selector", None, &selectors)]),
                    None,
                    "info",
                ),
            ];
            if snapshot_on {
                acts.push(program_action(&panel_name, t(req, "定点スナップ", "Snapshot"), format!("snapshot:{comp}:{ev}"), json!([]), None, "info"));
            }
            if video {
                acts.push(program_action(
                    &panel_name,
                    t(req, "録画開始", "Record"),
                    format!("record:{comp}:{ev}"),
                    json!([{ "name": "seconds", "label": t(req, "秒数", "Seconds"), "kind": "text", "hint": "1..3600 (default 30)" }]),
                    None,
                    "warn",
                ));
            }
            acts.push(program_action(&panel_name, t(req, "終了", "Done"), format!("done:{comp}:{ev}"), json!([]), None, "bad"));
            by_lane[1].push(json!({
                "key": format!("cam-adhoc-{comp}-{ev}"),
                "title": ev,
                "subtitle": t(req, "その場カメラセッション中", "Ad hoc camera session active"),
                "tone": "ok",
                "badges": [comp, t(req, "その場", "ad hoc")],
                "compartment": comp,
                "actions": acts,
            }));
        }

        // Ended ad hoc sessions and recent/stopped grants -> bounded parallel evidence lane
        let adhoc_slice = status["adhoc_recordings"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let recent_slice = status["recent_grants"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let (candidates, omitted) = select_evidence_candidates(adhoc_slice, recent_slice, req);
        if omitted > 0 {
            hints.push(if ja(req) {
                format!("{comp}: ほか {omitted} 件の証跡は省略しました（新しい順に {MAX_EVIDENCE_CARDS} 件を表示）")
            } else {
                format!("{comp}: {omitted} older evidence items omitted (showing newest {MAX_EVIDENCE_CARDS})")
            });
        }
        let counts = fetch_evidence_counts(&scoped, &candidates);
        for (c, (total, verified)) in candidates.iter().zip(counts) {
            by_lane[2].push(build_evidence_card(&panel_name, req, comp, &c.event, &c.badge, total, verified));
        }
    }

    if let Some(holder) = lock_seen {
        hints.insert(0, format!("{} {holder}", t(req, "カメラ使用中：", "Camera in use:")));
    }

    json!({
        "schema": "cpt.panel/1",
        "title": t(req, "カメラ・Playground", "Camera & Playground"),
        "badge": by_lane[1].len() as u64,
        "hint": if hints.is_empty() { Value::Null } else { json!(hints.join("\n")) },
        "view": {
            "type": "board",
            "lanes": lanes
                .iter()
                .zip(by_lane)
                .map(|((k, title, tone), items)| json!({ "key": k, "title": title, "tone": tone, "items": items }))
                .collect::<Vec<_>>(),
            "empty": t(req, "設定されたコンパートメントがありません", "No configured compartments"),
        },
    })
}

pub(super) fn run_cli(client: &Cpt) -> Result<()> {
    let raw = cpt_client::files::read_string_at_most(std::io::stdin().lock(), MAX_REQUEST_BYTES)?;
    let req: Value = if raw.trim().is_empty() { json!({}) } else { serde_json::from_str(&raw)? };
    println!("{}", render(client, &req));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_helpers_produce_localized_actions() {
        let a = program_action("playground", "1枚撮る", "capture:acme:ev1".into(), json!([]), None, "ok");
        assert_eq!(a["kind"], "program");
        assert_eq!(a["name"], "capture:acme:ev1");
        assert!(a.get("fields").is_none());
        let p = person_action("Probe", vec!["capture-camera".into(), "probe".into()], "acme", json!([]), None, "info");
        assert_eq!(p["kind"], "person");
        assert_eq!(p["compartment"], "acme");
        assert_eq!(t(&json!({"locale": "ja"}), "日本語", "English"), "日本語");
        assert_eq!(t(&json!({"locale": "en"}), "日本語", "English"), "English");
    }

    #[test]
    fn handoff_session_name_normalizes_and_bounds_length() {
        let simple = handoff_session_name("demo-1");
        assert_eq!(simple, "cam-demo-1");
        assert!(cpt_client::name::ok(&simple));

        let upper = handoff_session_name("My_Event_ID");
        assert!(cpt_client::name::ok(&upper), "got {upper}");
        assert!(upper.starts_with("cam-my-event-id-"), "got {upper}");
        assert_ne!(upper, handoff_session_name("my-event-id"), "transformed ids carry a hash");

        let long = "A".repeat(128);
        let norm_long = handoff_session_name(&long);
        assert!(norm_long.len() <= 63, "len {}", norm_long.len());
        assert!(cpt_client::name::ok(&norm_long), "got {norm_long}");
    }

    #[test]
    fn parse_record_seconds_is_strict() {
        assert_eq!(parse_record_seconds(None).unwrap(), 30);
        assert_eq!(parse_record_seconds(Some("  ")).unwrap(), 30);
        assert_eq!(parse_record_seconds(Some("120")).unwrap(), 120);
        assert!(parse_record_seconds(Some("0")).is_err());
        assert!(parse_record_seconds(Some("3601")).is_err());
        assert!(parse_record_seconds(Some("abc")).is_err());
    }

    #[test]
    fn format_capture_outcome_reports_details() {
        let ja_req = json!({ "locale": "ja" });
        let en_req = json!({ "locale": "en" });
        let rec = json!({ "status": "recorded", "path": "/a/b/ev-1-camera.jpg", "width": 1280, "height": 720, "slot": 1 });
        assert_eq!(format_capture_outcome(&en_req, "ev", &rec), "ev: ev-1-camera.jpg 1280x720 (slot 1)");
        let unch = json!({ "status": "unchanged", "same_as_slot": 4 });
        assert!(format_capture_outcome(&ja_req, "ev", &unch).contains("slot 4"));
        let busy = json!({ "status": "busy", "holder": "acme (probe)" });
        assert!(format_capture_outcome(&en_req, "ev", &busy).contains("acme (probe)"));
    }

    #[test]
    fn upcoming_grant_hides_capture_actions() {
        let req = json!({ "locale": "en" });
        let upcoming = json!({ "event": "ev-future", "active": false, "camera_video": true, "starts_in_seconds": 90, "remaining_seconds": 600 });
        let card = build_grant_card("playground", &req, "acme", &upcoming, true, &["uid:cam0".into()]).unwrap();
        assert!(card["subtitle"].as_str().unwrap().contains("Starts in: 90s"));
        let actions = card["actions"].as_array().unwrap();
        assert!(actions.iter().any(|a| a["kind"] == "person" && a["argv"][1] == "select"));
        assert!(actions.iter().any(|a| a["name"] == "stop:acme:ev-future"));
        assert!(!actions.iter().any(|a| a["name"] == "capture:acme:ev-future"));
        assert!(!actions.iter().any(|a| a["name"] == "snapshot:acme:ev-future"));
        assert!(!actions.iter().any(|a| a["name"] == "record:acme:ev-future"));
        assert!(!actions.iter().any(|a| a["name"] == "done:acme:ev-future"));

        let active = json!({ "event": "ev-now", "active": true, "camera_video": true, "starts_in_seconds": 0, "remaining_seconds": 300 });
        let card = build_grant_card("playground", &req, "acme", &active, true, &["uid:cam0".into()]).unwrap();
        let actions = card["actions"].as_array().unwrap();
        assert!(actions.iter().any(|a| a["name"] == "capture:acme:ev-now"));
        assert!(actions.iter().any(|a| a["name"] == "snapshot:acme:ev-now"));
        assert!(actions.iter().any(|a| a["name"] == "record:acme:ev-now"));
        assert!(actions.iter().any(|a| a["name"] == "done:acme:ev-now"));
    }

    #[test]
    fn missing_media_panel_offers_executable_next_actions() {
        let req = json!({ "locale": "en" });
        let p = missing_media_panel(&req, "not registered");
        let acts = p["actions"].as_array().unwrap();
        assert_eq!(acts.len(), 2);
        assert!(acts.iter().any(|a| a["kind"] == "go" && a["layout"] == "settings:devices" && a["filter"]["file"] == "ext/media.toml"));
        assert!(acts.iter().any(|a| a["kind"] == "go" && a["layout"] == "settings:operator" && a["filter"]["file"] == "ext/media.toml"));

        let pending = missing_media_panel(&req, "changed since accept: run cpt ext accept");
        let acts = pending["actions"].as_array().unwrap();
        assert!(acts.iter().any(|a| a["kind"] == "person" && a["argv"] == json!(["ext", "accept"]) && a.get("compartment").is_none()));
    }

    #[test]
    fn evidence_candidates_sort_newest_first_and_cap_explicitly() {
        let req = json!({ "locale": "en" });
        let adhoc: Vec<Value> = (0..12).map(|i| json!({ "event": format!("a{i}"), "running": i == 11, "until": 100 + i })).collect();
        let grants: Vec<Value> = (0..10).map(|i| json!({ "event": format!("g{i}"), "stopped": i == 9, "end_unix": 200 + i })).collect();
        let (picked, omitted) = select_evidence_candidates(&adhoc, &grants, &req);
        assert_eq!(picked.len(), MAX_EVIDENCE_CARDS);
        assert_eq!(omitted, 11 + 10 - MAX_EVIDENCE_CARDS);
        assert_eq!(picked[0].event, "g9");
        assert_eq!(picked[0].badge, "stopped");
        assert!(!picked.iter().any(|c| c.event == "a11"), "running session stays in active lane");
    }
}
