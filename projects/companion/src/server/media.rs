//! Pack asset serving, STT voice transcription, TTS synthesis, desk forwarding,
//! and bounded subprocess execution with sanitized environment variables.

use super::http::{err_json, ok_json, Request, Response, CSP, MAX_JSON_BODY, MAX_WAV_BODY, SVG_CSP};
use super::{PackEntry, SharedState};
use crate::bridge::CueInput;
use crate::pack::{builtin_asset_svg, read_verified_asset};
use crate::state::{Expression, Phase};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

const MAX_SAY_CHARS: usize = 2000;
const MAX_CMD_STDERR: u64 = 256 * 1024;
const MAX_DESK_OUTPUT: u64 = 256 * 1024;

pub fn serve_pack_asset(state: &SharedState, key: &str) -> Response {
    match state.active_entry() {
        PackEntry::Disk { root, pack, .. } => {
            let Some(asset) = pack.assets.get(key) else {
                return err_json(404, "asset not found");
            };
            match read_verified_asset(&root, asset) {
                Ok(bytes) => {
                    let (ct, csp) = asset_content_type(&asset.path, asset.mime.as_deref());
                    Response { status: 200, content_type: ct, body: bytes, csp }
                }
                Err(e) => err_json(500, e),
            }
        }
        PackEntry::Builtin { preset, .. } => match builtin_asset_svg(preset, key) {
            Some(svg) => Response { status: 200, content_type: "image/svg+xml; charset=utf-8", body: svg.into_bytes(), csp: SVG_CSP },
            None => err_json(404, "asset not found"),
        },
    }
}

fn asset_content_type(path: &str, mime: Option<&str>) -> (&'static str, &'static str) {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".svg") || mime == Some("image/svg+xml") {
        ("image/svg+xml; charset=utf-8", SVG_CSP)
    } else if lower.ends_with(".png") || mime == Some("image/png") {
        ("image/png", CSP)
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") || mime == Some("image/jpeg") {
        ("image/jpeg", CSP)
    } else if lower.ends_with(".webp") || mime == Some("image/webp") {
        ("image/webp", CSP)
    } else if lower.ends_with(".vrm") || lower.ends_with(".glb") || mime == Some("model/gltf-binary") {
        ("model/gltf-binary", CSP)
    } else {
        ("application/octet-stream", CSP)
    }
}

fn emit_recovery_snapshot(state: &SharedState) {
    let snap_ev = {
        let mut eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        eng.emit_snapshot(0)
    };
    if let Ok(sv) = serde_json::to_value(&snap_ev) {
        state.broadcast(&sv);
    }
}

fn demo_wav_and_events(state: &SharedState) -> Result<(Vec<u8>, Vec<crate::bridge::CompanionEvent>), Response> {
    let demo = synthesize_demo_wav();
    let evs = match state.engine.lock().unwrap_or_else(|e| e.into_inner()).wav_to_events(&demo, 40) {
        Ok(evs) => evs,
        Err(err) => {
            emit_recovery_snapshot(state);
            return Err(err_json(500, err));
        }
    };
    Ok((demo, evs))
}

struct TurnGuard<'a> {
    busy: &'a std::sync::atomic::AtomicBool,
}

impl<'a> TurnGuard<'a> {
    fn try_acquire(state: &'a SharedState) -> Result<Self, Response> {
        if state.turn_busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            return Ok(Self { busy: &state.turn_busy });
        }
        let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
        Err(err_json(
            429,
            if loc.is_en() {
                "another conversation or voice turn is already in progress"
            } else {
                "別の対話または音声処理を処理中です。完了までお待ちください。"
            },
        ))
    }
}

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        self.busy.store(false, Ordering::Release);
    }
}

pub fn handle_voice(req: &Request, state: &SharedState) -> Response {
    let _turn = match TurnGuard::try_acquire(state) {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let Some((stt_exe, stt_args)) = state.cfg.voice_stt.as_ref() else {
        return err_json(501, "voice transcription is not configured (pass --voice-stt <abs-exe>)");
    };
    if req.body.len() < 44 {
        return err_json(400, "empty or invalid WAV audio");
    }

    let (is_held, loc) = {
        let eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
        (eng.base().phase == Phase::Held, loc)
    };
    if is_held {
        return err_json(
            409,
            if loc.is_en() {
                "compartment is held; voice input is paused"
            } else {
                "コンパートメントが保留中のため音声入力を停止しています"
            },
        );
    }

    let listening_ev = {
        let mut eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        eng.emit_custom(CueInput {
            pts_us: 0,
            source: "voice-live",
            phase: Phase::Listening,
            expression: Expression::Listening,
            mouth: 0,
            clock: "worker",
            caption: Some(if loc.is_en() { "Transcribing…".into() } else { "文字にしています…".into() }),
        })
    };
    if let Ok(lv) = serde_json::to_value(&listening_ev) {
        state.broadcast(&lv);
    }

    let out = run_bounded_command(stt_exe, stt_args, state.cfg.root.as_deref(), Some(&req.body), MAX_JSON_BODY as u64, Duration::from_secs(60));
    emit_recovery_snapshot(state);

    let raw = match out {
        Ok(b) => b,
        Err(e) => return err_json(500, e),
    };
    let Ok(v) = serde_json::from_slice::<Value>(&raw) else {
        return err_json(500, "voice-stt did not return valid JSON");
    };
    if v["schema"].as_str() != Some("cpt.voice-utterance/1") {
        return err_json(500, "voice-stt did not return cpt.voice-utterance/1");
    }
    let cleaned: String = v["text"].as_str().unwrap_or("").chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let text = cleaned.trim();
    if !cpt_client::name::line_ok(text, MAX_SAY_CHARS) {
        return err_json(500, "voice-stt returned unsafe or oversized text");
    }
    ok_json(json!({
        "text": text,
        "provider": v["provider"],
        "duration_ms": v["duration_ms"],
    }))
}

/// Extract human-readable reply text from `cpt-desk` stdout (JSON or plain text).
pub fn parse_desk_reply(bytes: &[u8]) -> String {
    let raw = String::from_utf8_lossy(bytes).trim().to_owned();
    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        if v.is_object() {
            let reply = v["reply"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let report = v["report"].as_str().map(str::trim).filter(|s| !s.is_empty());
            return match (reply, report) {
                (Some(r), Some(rep)) if r != rep => format!("{r}\n\n{rep}"),
                (Some(r), _) => r.to_owned(),
                (None, Some(rep)) => rep.to_owned(),
                (None, None) => v["message"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or(raw),
            };
        }
    }
    raw
}

pub fn handle_say(req: &Request, state: &SharedState) -> Response {
    let _turn = match TurnGuard::try_acquire(state) {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
        return err_json(400, "invalid JSON");
    };
    let Some(raw_text) = v["text"].as_str() else {
        return err_json(400, "missing text");
    };
    let text = raw_text.trim();
    if text.is_empty() || !cpt_client::name::line_ok(text, MAX_SAY_CHARS) {
        return err_json(400, format!("text must be 1..={MAX_SAY_CHARS} chars without control characters"));
    }

    let (is_held, compartment, loc) = {
        let eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        let loc = *state.locale.lock().unwrap_or_else(|e| e.into_inner());
        (eng.base().phase == Phase::Held, eng.base().compartment.clone(), loc)
    };
    if is_held {
        return err_json(
            409,
            if loc.is_en() {
                "compartment is held; conversation is paused"
            } else {
                "コンパートメントが保留中のため対話を停止しています"
            },
        );
    }

    let thinking_ev = {
        let mut eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        eng.emit_custom(CueInput {
            pts_us: 0,
            source: "snapshot",
            phase: Phase::Thinking,
            expression: Expression::Thinking,
            mouth: 0,
            clock: "snapshot",
            caption: Some(if loc.is_en() { "Thinking…".into() } else { "考えています…".into() }),
        })
    };
    if let Ok(tv) = serde_json::to_value(&thinking_ev) {
        state.broadcast(&tv);
    }

    let reply = if let (Some(desk_exe), Some(cpt_exe), Some(root)) = (state.cfg.desk_exe.as_deref(), state.cfg.cpt_exe.as_deref(), state.cfg.root.as_deref()) {
        let args = vec!["--settings".into(), cpt_exe.to_string_lossy().into_owned(), "--to".into(), compartment.clone(), "say".into(), text.to_owned()];
        match run_bounded_command(desk_exe, &args, Some(root), None, MAX_DESK_OUTPUT, Duration::from_secs(120)) {
            Ok(bytes) => {
                if !state.cfg.offline {
                    if let Ok(next) = state.refresh_compartment(&compartment, loc) {
                        let st_v = serde_json::to_value(&next).ok();
                        let mut eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                        if eng.base().compartment == compartment {
                            let _ = eng.update_base(next, 0);
                            drop(eng);
                            if let Some(v) = st_v {
                                state.broadcast(&v);
                            }
                        }
                    }
                }
                let parsed = parse_desk_reply(&bytes);
                if parsed.is_empty() {
                    if loc.is_en() {
                        "(No reply)".into()
                    } else {
                        "（応答なし）".into()
                    }
                } else {
                    parsed
                }
            }
            Err(e) => {
                emit_recovery_snapshot(state);
                return err_json(500, e);
            }
        }
    } else if loc.is_en() {
        format!("[{compartment}] Received: \"{}\". Connect --desk to route messages to cpt-desk.", cpt_client::clip(text, 80))
    } else {
        format!("[{compartment}] 受け取りました: 「{}」。cpt-desk へ繋ぐ場合は --desk を指定してください。", cpt_client::clip(text, 80))
    };

    let mut tts_warning: Option<String> = None;
    let tts_input = cpt_client::clip(&reply, 4000);
    let (wav, mut events) = if let Some((tts_exe, tts_args)) = state.cfg.tts.as_ref() {
        match run_bounded_command(tts_exe, tts_args, state.cfg.root.as_deref(), Some(tts_input.as_bytes()), MAX_WAV_BODY as u64, Duration::from_secs(30)) {
            Ok(tts_wav) => {
                let res = state.engine.lock().unwrap_or_else(|e| e.into_inner()).wav_to_events(&tts_wav, 40);
                match res {
                    Ok(evs) => (tts_wav, evs),
                    Err(e) => {
                        tts_warning = Some(format!("tts WAV rejected ({e}); fell back to demo chime"));
                        match demo_wav_and_events(state) {
                            Ok(pair) => pair,
                            Err(resp) => return resp,
                        }
                    }
                }
            }
            Err(e) => {
                tts_warning = Some(format!("tts failed ({e}); fell back to demo chime"));
                match demo_wav_and_events(state) {
                    Ok(pair) => pair,
                    Err(resp) => return resp,
                }
            }
        }
    } else {
        match demo_wav_and_events(state) {
            Ok(pair) => pair,
            Err(resp) => return resp,
        }
    };

    if let Some(first) = events.first_mut() {
        first.caption = Some(cpt_client::clip(&reply, 200));
    }

    let mut out = json!({
        "reply": reply,
        "wav_base64": encode_base64(&wav),
        "events": events,
    });
    if let Some(warn) = tts_warning {
        out["tts_warning"] = json!(warn);
    }
    ok_json(out)
}

/// Run an external tool safely with sanitized environment (`cpt_client::kept_env()`),
/// bounded stdin, concurrent bounded stdout/stderr (no pipe deadlock), and wall-clock timeout.
pub fn run_bounded_command(
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    stdin_bytes: Option<&[u8]>,
    max_stdout: u64,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .envs(cpt_client::kept_env())
        .args(args)
        .stdin(if stdin_bytes.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;

    let writer_handle = stdin_bytes.map(|bytes| {
        let owned = bytes.to_vec();
        let mut stdin = child.stdin.take().expect("piped stdin");
        thread::spawn(move || {
            let _ = stdin.write_all(&owned);
            let _ = stdin.flush();
        })
    });

    let stdout_pipe = child.stdout.take().ok_or("missing child stdout")?;
    let stderr_pipe = child.stderr.take().ok_or("missing child stderr")?;
    let stdout_handle = thread::spawn(move || cpt_client::files::read_at_most(stdout_pipe, max_stdout));
    let stderr_handle = thread::spawn(move || cpt_client::files::read_at_most(stderr_pipe, MAX_CMD_STDERR));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| format!("wait {}: {e}", exe.display()))? {
            Some(st) => break st,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(w) = writer_handle {
                    let _ = w.join();
                }
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(format!("{} timed out after {}s", exe.display(), timeout.as_secs()));
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    };

    if let Some(w) = writer_handle {
        let _ = w.join();
    }
    let out_bytes = stdout_handle.join().map_err(|_| "stdout reader panicked")?.map_err(|e| format!("stdout: {e}"))?;
    let err_bytes = stderr_handle.join().map_err(|_| "stderr reader panicked")?.map_err(|e| format!("stderr: {e}"))?;

    if !status.success() {
        let msg = String::from_utf8_lossy(&err_bytes);
        return Err(format!("{} failed ({}): {}", exe.display(), status, msg.trim()));
    }
    Ok(out_bytes)
}

/// Synthesize a short ~0.72 s 16 kHz mono PCM16 gentle spoken-cadence envelope WAV
/// for immediate audio + lip-sync feedback without external TTS dependencies.
pub fn synthesize_demo_wav() -> Vec<u8> {
    const RATE: u32 = 16_000;
    const TOTAL_SAMPLES: usize = 11_520; // 720 ms
    let mut pcm = Vec::with_capacity(TOTAL_SAMPLES);
    for i in 0..TOTAL_SAMPLES {
        let t = i as f32 / RATE as f32;
        let env = if (0.04..0.22).contains(&t) {
            ((t - 0.04) / 0.18 * std::f32::consts::PI).sin()
        } else if (0.27..0.47).contains(&t) {
            ((t - 0.27) / 0.20 * std::f32::consts::PI).sin()
        } else if (0.52..0.70).contains(&t) {
            ((t - 0.52) / 0.18 * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        let carrier = (2.0 * std::f32::consts::PI * 330.0 * t).sin() * 0.55 + (2.0 * std::f32::consts::PI * 660.0 * t).sin() * 0.25;
        let sample = (carrier * env * 12_000.0) as i16;
        pcm.push(sample);
    }
    let data_bytes = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}
