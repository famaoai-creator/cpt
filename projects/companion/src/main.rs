#![forbid(unsafe_code)]

use cpt_companion::bridge::FusionEngine;
use cpt_companion::pack::{
    init_custom_pack, init_starter_pack, load_and_verify, rehash_pack, resolve_compartment_pack, CharacterKind, CharacterSummary, CustomPackSpec, RendererKind,
    StarterPreset,
};
use cpt_companion::panel::{handle_panel_request, MAX_PANEL_REQUEST_BYTES};
use cpt_companion::server::{build_server, run_server, validate_renderer_plugin_path, ServerConfig, Stt};
use cpt_companion::settings::{handle_check_settings, load_governed_settings, CompanionSettings, DICTATE, MAX_SETTINGS_CHECK_BYTES};
use cpt_companion::source::{fetch_compartment_snapshot, find_cpt, find_root};
use cpt_companion::state::{reduce_snapshot, CompanionState, Locale, SnapshotInput, STATE_SCHEMA};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_EVENT_LINE_BYTES: u64 = 64 * 1024;
const MAX_WAV_FILE_BYTES: u64 = 32 * 1024 * 1024;

fn usage() -> &'static str {
    "usage:
  cpt-companion init-pack <dir> [--preset fox|owl|guide] [--id <name>] [--kind animal|stylized-2d|human-copy|vrm-3d] [--renderer sprite-2d|vrm-3d|video-worker] [--consent-ref <ref>] [--image <path>] [--vrm <path>] [--name-ja <text>] [--name-en <text>]
  cpt-companion check-pack <path>
  cpt-companion rehash-pack <path>
  cpt-companion state --compartment <c> [--pack <path>] [--locale ja|en] [--cpt <abs>] [--root <dir>] [--offline]
  cpt-companion bridge --compartment <c> [--pack <path>] [--locale ja|en] [--cpt <abs>] [--root <dir>] [--offline]
  cpt-companion lipsync-wav --compartment <c> --wav <path> [--pack <path>] [--frame-ms 40] [--locale ja|en] [--cpt <abs>] [--root <dir>] [--offline]
  cpt-companion panel [--pack <path>] [--cpt <abs>] [--root <dir>]
  cpt-companion check-settings
  cpt-companion doctor [--cpt <abs>] [--root <dir>] [--json]
  cpt-companion serve --compartment <c> [--pack <path>] [--packs-dir <dir>] [--port 0] [--locale ja|en] [--cpt <abs>] [--root <dir>] [--desk <abs>] [--voice-stt <abs>] [--voice-stt-arg <arg>] [--tts <abs>] [--tts-arg <arg>] [--renderer-plugin <abs-mjs>] [--offline] [--voice-stdin]"
}

fn next_arg(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i).cloned().ok_or_else(|| format!("missing value for {flag}"))
}

fn resolve_summary(
    pack_path: Option<&Path>,
    compartment: &str,
    cpt_flag: Option<&Path>,
    root_flag: Option<&Path>,
    offline: bool,
) -> Result<CharacterSummary, String> {
    if let Some(p) = pack_path {
        return Ok(CharacterSummary::from_pack(&load_and_verify(p)?));
    }
    if !offline {
        if let (Ok(cpt), Ok(cwd)) = (find_cpt(cpt_flag), std::env::current_dir()) {
            if let Ok(root) = find_root(root_flag, &cwd) {
                if let Ok(gov) = load_governed_settings(&cpt, &root) {
                    return Ok(resolve_compartment_pack(compartment, gov.default_pack.as_deref(), &gov.compartment_packs, gov.packs_dir.as_deref()));
                }
            }
        }
    }
    Ok(CharacterSummary::default_builtin())
}

fn load_base_state(
    compartment: &str,
    locale: Locale,
    pack: &CharacterSummary,
    cpt_flag: Option<&Path>,
    root_flag: Option<&Path>,
    offline: bool,
) -> Result<CompanionState, String> {
    if offline {
        return reduce_snapshot(&SnapshotInput {
            compartment,
            locale,
            pack,
            queue_items: &[],
            hold_items: &[],
            work_items: &[],
            session_items: &[],
            desk_thinking: false,
            at_unix: cpt_client::now_unix(),
        });
    }
    let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
    let cpt_exe = find_cpt(cpt_flag)?;
    let root = find_root(root_flag, &cwd)?;
    fetch_compartment_snapshot(&cpt_exe, &root, compartment, locale, pack)
}

fn cmd_init_pack(args: &[String]) -> Result<(), String> {
    let mut dir: Option<PathBuf> = None;
    let mut preset = StarterPreset::Fox;
    let mut id: Option<String> = None;
    let mut kind: Option<CharacterKind> = None;
    let mut renderer: Option<RendererKind> = None;
    let mut consent_ref: Option<String> = None;
    let mut image: Option<PathBuf> = None;
    let mut vrm: Option<PathBuf> = None;
    let mut name_ja: Option<String> = None;
    let mut name_en: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--preset" => preset = StarterPreset::parse(&next_arg(args, &mut i, "--preset")?)?,
            "--id" => id = Some(next_arg(args, &mut i, "--id")?),
            "--kind" => kind = Some(CharacterKind::parse(&next_arg(args, &mut i, "--kind")?)?),
            "--renderer" => renderer = Some(RendererKind::parse(&next_arg(args, &mut i, "--renderer")?)?),
            "--consent-ref" => consent_ref = Some(next_arg(args, &mut i, "--consent-ref")?),
            "--image" => image = Some(PathBuf::from(next_arg(args, &mut i, "--image")?)),
            "--vrm" => vrm = Some(PathBuf::from(next_arg(args, &mut i, "--vrm")?)),
            "--name-ja" => name_ja = Some(next_arg(args, &mut i, "--name-ja")?),
            "--name-en" => name_en = Some(next_arg(args, &mut i, "--name-en")?),
            s if s.starts_with('-') => return Err(format!("unknown option {s}\n{}", usage())),
            s if dir.is_none() => dir = Some(PathBuf::from(s)),
            s => return Err(format!("unexpected argument {s}")),
        }
        i += 1;
    }
    let dir = dir.ok_or_else(|| format!("missing <dir>\n{}", usage()))?;
    let inferred_kind = kind.unwrap_or_else(|| {
        if consent_ref.is_some() {
            CharacterKind::HumanCopy
        } else if vrm.is_some() || renderer == Some(RendererKind::Vrm3d) {
            CharacterKind::Vrm3d
        } else if matches!(preset, StarterPreset::Guide) || image.is_some() {
            CharacterKind::Stylized2d
        } else {
            CharacterKind::Animal
        }
    });

    let pack = if matches!(inferred_kind, CharacterKind::HumanCopy | CharacterKind::Vrm3d)
        || renderer.is_some()
        || image.is_some()
        || vrm.is_some()
        || consent_ref.is_some()
    {
        let pack_id = id.as_deref().ok_or("missing --id <pack-id> for custom character pack")?;
        init_custom_pack(
            &dir,
            &CustomPackSpec {
                id: pack_id,
                kind: inferred_kind,
                renderer,
                image_path: image.as_deref(),
                vrm_path: vrm.as_deref(),
                consent_ref: consent_ref.as_deref(),
                name_ja: name_ja.as_deref(),
                name_en: name_en.as_deref(),
            },
        )?
    } else {
        init_starter_pack(&dir, preset, id.as_deref().unwrap_or(preset.default_id()), inferred_kind)?
    };
    println!("{}", serde_json::to_string_pretty(&pack).map_err(|e| e.to_string())?);
    Ok(())
}

fn cmd_check_pack(args: &[String]) -> Result<(), String> {
    if args.len() != 1 {
        return Err("usage: cpt-companion check-pack <path>".into());
    }
    let pack = load_and_verify(Path::new(&args[0]))?;
    println!("{}", serde_json::to_string_pretty(&pack).map_err(|e| e.to_string())?);
    Ok(())
}

fn cmd_rehash_pack(args: &[String]) -> Result<(), String> {
    if args.len() != 1 {
        return Err("usage: cpt-companion rehash-pack <path>".into());
    }
    let pack = rehash_pack(Path::new(&args[0]))?;
    println!("{}", serde_json::to_string_pretty(&pack).map_err(|e| e.to_string())?);
    Ok(())
}

struct CommonOpts {
    compartment: Option<String>,
    pack: Option<PathBuf>,
    packs_dir: Option<PathBuf>,
    locale: Option<Locale>,
    cpt: Option<PathBuf>,
    root: Option<PathBuf>,
    offline: bool,
    wav: Option<PathBuf>,
    frame_ms: u64,
    port: Option<u16>,
    desk: Option<PathBuf>,
    voice_stt: Option<PathBuf>,
    voice_stt_args: Vec<String>,
    tts: Option<PathBuf>,
    tts_args: Vec<String>,
    renderer_plugin: Option<PathBuf>,
    voice_stdin: bool,
}

fn parse_common(args: &[String], allow_wav: bool, allow_serve: bool) -> Result<CommonOpts, String> {
    let mut opts = CommonOpts {
        compartment: None,
        pack: None,
        packs_dir: None,
        locale: None,
        cpt: None,
        root: None,
        offline: false,
        wav: None,
        frame_ms: 40,
        port: None,
        desk: None,
        voice_stt: None,
        voice_stt_args: Vec::new(),
        tts: None,
        tts_args: Vec::new(),
        renderer_plugin: None,
        voice_stdin: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--compartment" => opts.compartment = Some(next_arg(args, &mut i, "--compartment")?),
            "--pack" => opts.pack = Some(PathBuf::from(next_arg(args, &mut i, "--pack")?)),
            "--packs-dir" if allow_serve => opts.packs_dir = Some(PathBuf::from(next_arg(args, &mut i, "--packs-dir")?)),
            "--locale" => opts.locale = Some(Locale::parse(&next_arg(args, &mut i, "--locale")?)?),
            "--cpt" => opts.cpt = Some(PathBuf::from(next_arg(args, &mut i, "--cpt")?)),
            "--root" => opts.root = Some(PathBuf::from(next_arg(args, &mut i, "--root")?)),
            "--offline" => opts.offline = true,
            "--wav" if allow_wav => opts.wav = Some(PathBuf::from(next_arg(args, &mut i, "--wav")?)),
            "--frame-ms" if allow_wav => {
                let raw = next_arg(args, &mut i, "--frame-ms")?;
                opts.frame_ms = raw.parse().map_err(|_| format!("invalid --frame-ms {raw:?}"))?;
            }
            "--port" if allow_serve => {
                let raw = next_arg(args, &mut i, "--port")?;
                opts.port = Some(raw.parse().map_err(|_| format!("invalid --port {raw:?}"))?);
            }
            "--desk" if allow_serve => opts.desk = Some(PathBuf::from(next_arg(args, &mut i, "--desk")?)),
            "--voice-stt" if allow_serve => opts.voice_stt = Some(PathBuf::from(next_arg(args, &mut i, "--voice-stt")?)),
            "--voice-stt-arg" if allow_serve => opts.voice_stt_args.push(next_arg(args, &mut i, "--voice-stt-arg")?),
            "--tts" if allow_serve => opts.tts = Some(PathBuf::from(next_arg(args, &mut i, "--tts")?)),
            "--tts-arg" if allow_serve => opts.tts_args.push(next_arg(args, &mut i, "--tts-arg")?),
            "--renderer-plugin" if allow_serve => opts.renderer_plugin = Some(PathBuf::from(next_arg(args, &mut i, "--renderer-plugin")?)),
            "--voice-stdin" if allow_serve => opts.voice_stdin = true,
            s => return Err(format!("unknown option {s}\n{}", usage())),
        }
        i += 1;
    }
    Ok(opts)
}

fn check_abs_exe(flag: &str, path: &Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_file() {
        return Err(format!("{flag} {}: must be an absolute path to an existing executable", path.display()));
    }
    Ok(())
}

fn cmd_state(args: &[String]) -> Result<(), String> {
    let opts = parse_common(args, false, false)?;
    let comp = opts.compartment.as_deref().ok_or("missing --compartment")?;
    let summary = resolve_summary(opts.pack.as_deref(), comp, opts.cpt.as_deref(), opts.root.as_deref(), opts.offline)?;
    let state = load_base_state(comp, opts.locale.unwrap_or(Locale::Ja), &summary, opts.cpt.as_deref(), opts.root.as_deref(), opts.offline)?;
    println!("{}", serde_json::to_string(&state).map_err(|e| e.to_string())?);
    Ok(())
}

fn cmd_bridge(args: &[String]) -> Result<(), String> {
    let opts = parse_common(args, false, false)?;
    let comp = opts.compartment.as_deref().ok_or("missing --compartment")?;
    let summary = resolve_summary(opts.pack.as_deref(), comp, opts.cpt.as_deref(), opts.root.as_deref(), opts.offline)?;

    let locale = opts.locale.unwrap_or(Locale::Ja);
    let (cpt_exe, root, base) = if opts.offline {
        (None, None, load_base_state(comp, locale, &summary, None, None, true)?)
    } else {
        let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
        let cpt = find_cpt(opts.cpt.as_deref())?;
        let r = find_root(opts.root.as_deref(), &cwd)?;
        let st = fetch_compartment_snapshot(&cpt, &r, comp, locale, &summary)?;
        (Some(cpt), Some(r), st)
    };

    let mut engine = FusionEngine::new(base);
    let mut last_refresh = Instant::now();

    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let init_ev = engine.emit_snapshot(0);
    writeln!(stdout, "{}", serde_json::to_string(&init_ev).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    stdout.flush().map_err(|e| e.to_string())?;

    let mut stdin = io::BufReader::new(io::stdin().lock());
    while let Some(line) = cpt_client::files::read_line_at_most(&mut stdin, MAX_EVENT_LINE_BYTES).map_err(|e| e.to_string())? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let (Some(cpt), Some(r)) = (cpt_exe.as_deref(), root.as_deref()) {
            if last_refresh.elapsed() >= Duration::from_secs(2) {
                last_refresh = Instant::now();
                if let Ok(next) = fetch_compartment_snapshot(cpt, r, comp, locale, &summary) {
                    if next.phase != engine.base().phase || next.compartment != engine.base().compartment {
                        let ev = engine.update_base(next, 0);
                        writeln!(stdout, "{}", serde_json::to_string(&ev).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                        stdout.flush().map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        let val: Value = serde_json::from_str(trimmed).map_err(|e| format!("invalid presentation JSON: {e}"))?;
        if val["schema"].as_str() == Some(STATE_SCHEMA) {
            let next: CompanionState = serde_json::from_value(val).map_err(|e| format!("invalid companion state: {e}"))?;
            let ev = engine.update_base(next, 0);
            writeln!(stdout, "{}", serde_json::to_string(&ev).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            stdout.flush().map_err(|e| e.to_string())?;
        } else if let Some(ev) = engine.accept_voice_presentation(&val) {
            writeln!(stdout, "{}", serde_json::to_string(&ev).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            stdout.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn cmd_lipsync_wav(args: &[String]) -> Result<(), String> {
    let opts = parse_common(args, true, false)?;
    let comp = opts.compartment.as_deref().ok_or("missing --compartment")?;
    let wav_path = opts.wav.as_deref().ok_or("missing --wav")?;
    let summary = resolve_summary(opts.pack.as_deref(), comp, opts.cpt.as_deref(), opts.root.as_deref(), opts.offline)?;
    let base = load_base_state(comp, opts.locale.unwrap_or(Locale::Ja), &summary, opts.cpt.as_deref(), opts.root.as_deref(), opts.offline)?;
    let wav_bytes = cpt_client::files::read_file_at_most(wav_path, MAX_WAV_FILE_BYTES).map_err(|e| format!("{}: {e}", wav_path.display()))?;
    let mut engine = FusionEngine::new(base);
    let events = engine.wav_to_events(&wav_bytes, opts.frame_ms)?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for ev in events {
        writeln!(stdout, "{}", serde_json::to_string(&ev).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    stdout.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn cmd_panel(args: &[String]) -> Result<(), String> {
    let opts = parse_common(args, false, false)?;
    let explicit_pack = match opts.pack.as_deref() {
        Some(p) => Some(CharacterSummary::from_pack(&load_and_verify(p)?)),
        None => None,
    };
    let mut stdin = io::stdin().lock();
    let raw = cpt_client::files::read_string_at_most(&mut stdin, MAX_PANEL_REQUEST_BYTES).map_err(|e| e.to_string())?;
    let panel = handle_panel_request(&raw, explicit_pack.as_ref(), opts.cpt.as_deref(), opts.root.as_deref())?;
    println!("{}", serde_json::to_string(&panel).map_err(|e| e.to_string())?);
    Ok(())
}

fn cmd_check_settings(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err("usage: cpt-companion check-settings".into());
    }
    let mut stdin = io::stdin().lock();
    let raw = cpt_client::files::read_string_at_most(&mut stdin, MAX_SETTINGS_CHECK_BYTES).map_err(|e| e.to_string())?;
    let res = handle_check_settings(&raw)?;
    println!("{}", serde_json::to_string(&res).map_err(|e| e.to_string())?);
    Ok(())
}

fn cmd_doctor(args: &[String]) -> Result<(), String> {
    let mut cpt_flag: Option<PathBuf> = None;
    let mut root_flag: Option<PathBuf> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cpt" => cpt_flag = Some(PathBuf::from(next_arg(args, &mut i, "--cpt")?)),
            "--root" => root_flag = Some(PathBuf::from(next_arg(args, &mut i, "--root")?)),
            "--json" => json_out = true,
            s => return Err(format!("unknown option {s}\nusage: cpt-companion doctor [--cpt <abs>] [--root <dir>] [--json]")),
        }
        i += 1;
    }

    let builtins: Vec<&str> = [StarterPreset::Fox, StarterPreset::Owl, StarterPreset::Guide].iter().map(|p| p.default_id()).collect();
    let mut issues: Vec<String> = Vec::new();
    let mut packs_ok: Vec<String> = Vec::new();
    let mut tools: Vec<Value> = Vec::new();

    let cpt_res = find_cpt(cpt_flag.as_deref());
    let cpt_str = match &cpt_res {
        Ok(p) => p.display().to_string(),
        Err(e) => {
            issues.push(format!("cpt: {e}"));
            String::new()
        }
    };

    let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
    let root_res = find_root(root_flag.as_deref(), &cwd);
    let root_str = match &root_res {
        Ok(r) => r.display().to_string(),
        Err(e) => {
            issues.push(format!("root: {e}"));
            String::new()
        }
    };

    let mut packs_dir_str: Option<String> = None;
    let mut settings_ok = true;
    if let (Ok(cpt), Ok(root)) = (&cpt_res, &root_res) {
        match load_governed_settings(cpt, root) {
            Ok(gov) => {
                if let Some(dir) = &gov.packs_dir {
                    packs_dir_str = Some(dir.display().to_string());
                    match fs::symlink_metadata(dir) {
                        Ok(m) if !m.file_type().is_symlink() && m.is_dir() => {
                            if let Ok(rd) = fs::read_dir(dir) {
                                let mut subdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                                subdirs.sort();
                                for sub in subdirs.into_iter().take(64) {
                                    let Ok(sm) = fs::symlink_metadata(&sub) else { continue };
                                    if sm.file_type().is_symlink() || !sm.is_dir() || !sub.join("pack.json").is_file() {
                                        continue;
                                    }
                                    match load_and_verify(&sub) {
                                        Ok(pack) => packs_ok.push(pack.id),
                                        Err(e) => issues.push(format!("pack {}: {e}", sub.display())),
                                    }
                                }
                            }
                        }
                        Ok(_) => issues.push(format!("packs_dir {}: must be a non-symlink directory", dir.display())),
                        Err(e) => issues.push(format!("packs_dir {}: {e}", dir.display())),
                    }
                }
                for (flag, path_opt) in [("--desk", &gov.desk), ("--voice-stt", &gov.voice_stt), ("--tts", &gov.tts)] {
                    if let Some(p) = path_opt {
                        let status = check_abs_exe(flag, p);
                        tools.push(json!({ "name": flag, "path": p.display().to_string(), "ok": status.is_ok() }));
                        if let Err(e) = status {
                            issues.push(e);
                        }
                    }
                }
                if let Some(rp) = &gov.renderer_plugin {
                    let status = validate_renderer_plugin_path(rp);
                    tools.push(json!({ "name": "--renderer-plugin", "path": rp.display().to_string(), "ok": status.is_ok() }));
                    if let Err(e) = status {
                        issues.push(e);
                    }
                }
                let mut available: std::collections::BTreeSet<&str> = builtins.iter().copied().collect();
                for pid in &packs_ok {
                    available.insert(pid.as_str());
                }
                if let Some(def) = &gov.default_pack {
                    if !available.contains(def.as_str()) {
                        issues.push(format!("default_pack {def:?}: not found in built-ins or packs_dir"));
                    }
                }
                for (comp, pid) in &gov.compartment_packs {
                    if !available.contains(pid.as_str()) {
                        issues.push(format!("compartments.{comp}.pack {pid:?}: not found in built-ins or packs_dir"));
                    }
                }
            }
            Err(e) => {
                settings_ok = false;
                issues.push(e);
            }
        }
    }

    let ok = issues.is_empty();
    if json_out {
        let doc = json!({
            "ok": ok,
            "builtins": builtins,
            "cpt": if cpt_str.is_empty() { Value::Null } else { json!(cpt_str) },
            "root": if root_str.is_empty() { Value::Null } else { json!(root_str) },
            "settings_ok": settings_ok,
            "packs_dir": packs_dir_str,
            "packs_ok": packs_ok,
            "tools": tools,
            "issues": issues,
        });
        println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
    } else {
        println!("cpt-companion doctor: {}", if ok { "ok" } else { "issues found" });
        println!("  builtins: {}", builtins.join(", "));
        if !cpt_str.is_empty() {
            println!("  cpt:      {cpt_str}");
        }
        if !root_str.is_empty() {
            println!("  root:     {root_str}");
        }
        if !packs_ok.is_empty() {
            println!("  packs:    {}", packs_ok.join(", "));
        }
        for issue in &issues {
            println!("  issue:    {issue}");
        }
    }
    if ok {
        Ok(())
    } else {
        Err(format!("{} diagnostic issue(s) found", issues.len()))
    }
}

fn cmd_serve(args: &[String]) -> Result<(), String> {
    let opts = parse_common(args, false, true)?;
    let comp = opts.compartment.ok_or("missing --compartment")?;
    cpt_client::name::check("compartment", &comp)?;

    let pack = match opts.pack {
        Some(p) => {
            let verified = load_and_verify(&p)?;
            let root = if p.is_dir() { p } else { p.parent().ok_or("pack has no parent directory")?.to_path_buf() };
            Some((root, verified))
        }
        None => None,
    };

    let (cpt_exe, root, governed) = if opts.offline {
        (None, None, CompanionSettings::default())
    } else {
        let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
        let cpt = find_cpt(opts.cpt.as_deref())?;
        let r = find_root(opts.root.as_deref(), &cwd)?;
        let cfg = load_governed_settings(&cpt, &r)?;
        (Some(cpt), Some(r), cfg)
    };

    let desk_exe = opts.desk.or(governed.desk);
    if let Some(d) = &desk_exe {
        check_abs_exe("--desk", d)?;
    }

    let voice_stt = match opts.voice_stt.or(governed.voice_stt) {
        Some(exe) => {
            check_abs_exe("--voice-stt", &exe)?;
            let args = if opts.voice_stt_args.is_empty() { governed.voice_stt_args } else { opts.voice_stt_args };
            Some(Stt::Program(exe, args))
        }
        None if governed.dictate => {
            if let (Some(cpt), Some(root)) = (&cpt_exe, &root) {
                // A use the person requires and cannot be had stops it before the page is there.
                cpt_client::Cpt::new(cpt).in_dir(root).uses("companion", DICTATE.0, &comp).missing().map_err(|e| e.to_string())?;
            }
            Some(Stt::Use)
        }
        None => None,
    };
    let tts = match opts.tts.or(governed.tts) {
        Some(exe) => {
            check_abs_exe("--tts", &exe)?;
            let args = if opts.tts_args.is_empty() { governed.tts_args } else { opts.tts_args };
            Some((exe, args))
        }
        None => None,
    };

    let renderer_plugin = opts.renderer_plugin.or(governed.renderer_plugin);
    if let Some(rp) = &renderer_plugin {
        validate_renderer_plugin_path(rp)?;
    }

    let server = build_server(ServerConfig {
        compartment: comp,
        locale: opts.locale.or(governed.locale).unwrap_or(Locale::Ja),
        pack,
        packs_dir: opts.packs_dir.or(governed.packs_dir),
        default_pack: governed.default_pack,
        compartment_packs: governed.compartment_packs,
        cpt_exe,
        root,
        desk_exe,
        voice_stt,
        tts,
        renderer_plugin,
        offline: opts.offline,
        port: opts.port.or(governed.port).unwrap_or(0),
    })?;

    println!("http://127.0.0.1:{}/#k={}", server.port, server.key);
    io::stdout().flush().map_err(|e| e.to_string())?;
    run_server(server, opts.voice_stdin)
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        return Err(usage().into());
    };
    match cmd.as_str() {
        "init-pack" => cmd_init_pack(rest),
        "check-pack" => cmd_check_pack(rest),
        "rehash-pack" => cmd_rehash_pack(rest),
        "state" => cmd_state(rest),
        "bridge" => cmd_bridge(rest),
        "lipsync-wav" => cmd_lipsync_wav(rest),
        "panel" => cmd_panel(rest),
        "check-settings" => cmd_check_settings(rest),
        "doctor" => cmd_doctor(rest),
        "serve" => cmd_serve(rest),
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(())
        }
        other => Err(format!("unknown subcommand {other:?}\n{}", usage())),
    }
}

fn main() -> std::process::ExitCode {
    cpt_client::finish("cpt-companion", run().map(|()| std::process::ExitCode::SUCCESS))
}
