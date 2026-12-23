//! `cpt-gui`: an out-of-core, fail-closed, non-replaying MCP stdio proxy around MIT `cua-driver`.
//!
//! It locks `cua-driver mcp --pid <PID>` to one exact process and enforces local guardrails
//! before any JSON-RPC `tools/call` reaches the driver:
//! * Only the tools and arguments known to observe ([`changes`]) are observation. Every other
//!   call, a tool of a later driver included, counts as changing the app.
//! * `--read-only`: refuses every call that is not observation.
//! * `--allow-foreground`: refuses what brings the app forward unless explicitly opted in.
//! * `--max-actions <N>`: caps the actions forwarded (default 50), by this process or, with
//!   `--count-file`, by every one that shares the file.
//! * With `--cpt` it runs the `cua-driver` that `cpt tools` lists as ready, and not one that changed
//!   since it was pinned.
//! * The driver sends no usage data and looks for no updates ([`DRIVER_ENV`]).
//! * Non-replaying: the driver is never restarted. If it is lost during a call that may have
//!   changed the app, no answer is made up: cpt-gui ends, and cpt records the outcome as unknown.
#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const MAX_CLIENT_LINE_BYTES: u64 = 4 << 20;
const MAX_DRIVER_LINE_BYTES: u64 = 16 << 20;
const MAX_COUNT_BYTES: u64 = 1024;
const DEFAULT_MAX_ACTIONS: usize = 50;
/// `cua-driver`'s tools that only observe (its MCP tools reference: "Effect: read-only").
/// `clipboard_read` is left out: it reads what other apps put there.
const OBSERVING_TOOLS: &[&str] = &[
    "check_for_update",
    "debug_window_info",
    "get_agent_cursor_state",
    "get_browser_state",
    "get_config",
    "get_cursor_position",
    "get_desktop_state",
    "get_guide",
    "get_recording_state",
    "get_screen_size",
    "get_session",
    "get_window_state",
    "health_report",
    "list_apps",
    "list_sessions",
    "list_windows",
    "parse_visual_regions",
    "verify_state",
    "zoom",
];
/// The arguments with which the packed `computer` tool still only observes (0.85.0's, as it
/// lists them with `--pid`). `window` is left out: it switches to another window of the app.
const OBSERVING_COMPUTER_ARGS: &[&str] =
    &["format", "image_only", "include_screenshot", "max_width", "quality", "query", "replay", "session", "stop", "view", "wait_for", "wait_ms"];
/// The driver's id in `cpt tools`.
const TOOL_ID: &str = "cua_driver";
const MAX_TOOLS_BYTES: usize = 1 << 20;
/// Told to the driver, which with `--pid` runs in the process started here: no usage data, no
/// update check, no scripts (their actions cannot be counted).
const DRIVER_ENV: &[(&str, &str)] =
    &[("DO_NOT_TRACK", "1"), ("CUA_DRIVER_RS_TELEMETRY_ENABLED", "false"), ("CUA_DRIVER_RS_UPDATE_CHECK", "false"), ("CUA_DRIVER_DISABLE_RUN_SCRIPT", "1")];
/// Lets the driver capture where macOS may ask the person first. Without it the driver never
/// captures with `--pid`, even where the capture is allowed already: it cannot tell.
const CAPTURE_PROMPT_ENV: &str = "CUA_DRIVER_ALLOW_CAPTURE_CONSENT_ALERT";
/// What the driver answers when it has no picture of the window; why is only on its stderr.
const NO_PICTURE: &str = "missing driver data";
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_METHOD_NOT_FOUND: i64 = -32601;
const ERR_PARSE_ERROR: i64 = -32700;
const ERR_DRIVER_DISCONNECTED: i64 = -32002;

#[derive(Debug)]
struct Config {
    pid: u32,
    driver: Option<PathBuf>,
    cpt: Option<PathBuf>,
    read_only: bool,
    allow_foreground: bool,
    allow_capture_prompt: bool,
    max_actions: usize,
    count_file: Option<PathBuf>,
}

fn usage() -> String {
    "usage: cpt-gui --pid <PID> [--cpt <abs-path> | --driver <abs-path>] [--read-only] [--max-actions N] [--count-file <abs-path>] [--allow-foreground] [--allow-capture-prompt]"
        .to_owned()
}

fn parse_args(args: &[String]) -> Result<Config, String> {
    let mut pid: Option<u32> = None;
    let mut driver: Option<PathBuf> = None;
    let mut cpt: Option<PathBuf> = None;
    let mut read_only = false;
    let mut allow_foreground = false;
    let mut allow_capture_prompt = false;
    let mut max_actions = DEFAULT_MAX_ACTIONS;
    let mut count_file: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--read-only" => read_only = true,
            "--allow-foreground" => allow_foreground = true,
            "--allow-capture-prompt" => allow_capture_prompt = true,
            "--pid" => {
                i += 1;
                let v = args.get(i).ok_or_else(usage)?;
                let parsed: u32 = v.parse().map_err(|_| format!("invalid --pid {v:?}: expected a positive integer"))?;
                if parsed == 0 {
                    return Err("invalid --pid 0: PID must be greater than zero".to_owned());
                }
                pid = Some(parsed);
            }
            flag @ ("--driver" | "--cpt") => {
                i += 1;
                let p = PathBuf::from(args.get(i).ok_or_else(usage)?);
                if !p.is_absolute() || !p.is_file() {
                    return Err(format!("invalid {flag} {}: must be an existing absolute file path", p.display()));
                }
                *(if flag == "--cpt" { &mut cpt } else { &mut driver }) = Some(p);
            }
            "--max-actions" => {
                i += 1;
                let v = args.get(i).ok_or_else(usage)?;
                max_actions = v.parse().map_err(|_| format!("invalid --max-actions {v:?}: expected a non-negative integer"))?;
            }
            "--count-file" => {
                i += 1;
                let p = PathBuf::from(args.get(i).ok_or_else(usage)?);
                if !p.is_absolute() {
                    return Err(format!("invalid --count-file {}: must be an absolute path", p.display()));
                }
                count_file = Some(p);
            }
            "--help" | "-h" => return Err(usage()),
            other => return Err(format!("unknown flag {other}\n{}", usage())),
        }
        i += 1;
    }

    if cpt.is_some() && driver.is_some() {
        return Err("--cpt and --driver both say which cua-driver to run: give one".to_owned());
    }
    Ok(Config { pid: pid.ok_or_else(usage)?, driver, cpt, read_only, allow_foreground, allow_capture_prompt, max_actions, count_file })
}

/// The `cua-driver` that `cpt tools` lists as ready to run on this machine.
fn managed_driver(cpt: &Path) -> Result<PathBuf, String> {
    let cannot = |why: &str| format!("cpt has no {TOOL_ID} to run: {why}");
    let listed = cpt_client::Cpt::new(cpt).call_bounded(&["tools"], "cpt.tools/1", MAX_TOOLS_BYTES).map_err(|e| cannot(&e.message))?;
    let tool = listed.value["items"].as_array().and_then(|l| l.iter().find(|t| t["tool_id"] == TOOL_ID)).ok_or_else(|| cannot("cpt tools does not list it"))?;
    match (tool["stage"].as_str(), tool["path"].as_str()) {
        (Some("trial" | "installed" | "pinned"), Some(path)) if Path::new(path).is_absolute() => Ok(PathBuf::from(path)),
        (stage, _) => Err(cannot(tool["reason"].as_str().or(stage).unwrap_or("cpt tools does not say where it is"))),
    }
}

fn resolve_driver(cfg: &Config) -> Result<PathBuf, String> {
    if let Some(p) = &cfg.driver {
        return Ok(p.clone());
    }
    if let Some(cpt) = &cfg.cpt {
        return managed_driver(cpt);
    }
    let path_env = std::env::var_os("PATH").ok_or_else(|| "PATH is not set and neither --cpt nor --driver was given".to_owned())?;
    cpt_client::platform::find_on("cua-driver", &path_env)
        .ok_or_else(|| "cua-driver was not found on PATH (cpt tools install cua_driver, then pass --cpt <abs-path>; or pass --driver <abs-path>)".to_owned())
}

/// How many actions a call may make: 0 only for what is known to observe. A list counts by
/// its length, and one that is not a list as an action.
fn changes(tool: &str, args: &Value) -> usize {
    if OBSERVING_TOOLS.contains(&tool) {
        return 0;
    }
    let empty = serde_json::Map::new();
    let args = match args {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return 1,
    };
    let listed = ["actions", "steps", "drags"]
        .iter()
        .filter_map(|k| args.get(*k))
        .fold(0usize, |n, v| n.saturating_add(if v.is_null() { 0 } else { v.as_array().map_or(1, Vec::len) }));
    let observes = match tool {
        "computer" => args.keys().all(|k| matches!(k.as_str(), "actions" | "steps") || OBSERVING_COMPUTER_ARGS.contains(&k.as_str())),
        "apps" => args.is_empty(),
        _ => false,
    };
    if observes {
        listed
    } else {
        listed.max(1)
    }
}

/// Whether a call asks for the app to come forward, in its own arguments or in a step's.
fn requests_foreground(tool: &str, args: &Value) -> bool {
    fn asks(v: &Value) -> bool {
        match v {
            Value::Object(m) => m.iter().any(|(k, v)| match k.as_str() {
                "focus" | "foreground" | "foreground_fallback" => !matches!(v, Value::Null | Value::Bool(false)),
                "delivery_mode" => !v.is_null() && v != "background",
                "bring_to_front" => true,
                "tool" | "name" | "kind" if v == "bring_to_front" => true,
                _ => asks(v),
            }),
            Value::Array(items) => items.iter().any(asks),
            _ => false,
        }
    }
    tool == "bring_to_front" || asks(args)
}

/// The actions forwarded so far.
enum Used {
    Here(usize),
    /// Kept in a file for one PID: `{"pid": 4242, "used": 12}`, held locked while it changes.
    Shared(PathBuf),
}

impl Used {
    /// Take `n` of `max` for `pid` before they are forwarded; `Err` says why not. A count that
    /// cannot be read or kept refuses.
    fn take(&mut self, pid: u32, n: usize, max: usize) -> Result<(), String> {
        let within = |used: usize| match used.checked_add(n) {
            Some(total) if total <= max => Ok(total),
            _ => Err(format!("cpt-gui action budget exceeded ({used}/{max}, requested {n})")),
        };
        match self {
            Used::Here(used) => *used = within(*used)?,
            Used::Shared(path) => {
                let cannot = |e: String| format!("cpt-gui cannot keep the action count in {}: {e}", path.display());
                let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&*path).map_err(|e| cannot(e.to_string()))?;
                let held = cpt_client::files::Locked::wait(file).map_err(|e| cannot(e.to_string()))?;
                let mut file = held.file();
                let text = cpt_client::files::read_string_at_most(file, MAX_COUNT_BYTES).map_err(|e| cannot(e.to_string()))?;
                let used = if text.trim().is_empty() {
                    0
                } else {
                    let v: Value = serde_json::from_str(&text).map_err(|_| cannot("it is not a count".into()))?;
                    match (v["pid"].as_u64(), v["used"].as_u64().and_then(|u| usize::try_from(u).ok())) {
                        (Some(p), Some(used)) if p == u64::from(pid) => used,
                        (Some(_), Some(_)) => 0,
                        _ => return Err(cannot("it is not a count".into())),
                    }
                };
                let body = json!({ "pid": pid, "used": within(used)? }).to_string();
                file.rewind()
                    .and_then(|()| file.set_len(0))
                    .and_then(|()| file.write_all(body.as_bytes()))
                    .and_then(|()| file.sync_all())
                    .map_err(|e| cannot(e.to_string()))?;
            }
        }
        Ok(())
    }
}

fn json_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

fn tool_error(id: Value, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": message.into() }],
            "isError": true,
        }
    })
}

/// Say what to do about an answer without a picture of the window.
fn explain_no_picture(reply: &mut Value, cfg: &Config) {
    let Some(content) = reply["result"]["content"].as_array_mut() else { return };
    if !content.iter().any(|c| c["text"].as_str().is_some_and(|t| t.starts_with(NO_PICTURE))) {
        return;
    }
    let todo = if cfg.allow_capture_prompt {
        "The app may have no window on screen, or the program that started cpt-gui may lack Screen Recording or Accessibility (System Settings > Privacy & Security). Ask the person to look."
    } else {
        "On macOS cua-driver does not capture until it may raise the system's question. Ask the person to restart cpt-gui with --allow-capture-prompt while they are at the screen."
    };
    content.push(json!({ "type": "text", "text": format!("cpt-gui: no picture of the window. {todo}") }));
}

fn scope_note(cfg: &Config) -> String {
    format!(" [cpt-gui scope: pid={}, read_only={}, allow_foreground={}, max_actions={}]", cfg.pid, cfg.read_only, cfg.allow_foreground, cfg.max_actions)
}

fn shutdown_child(mut child: Child) {
    drop(child.stdin.take());
    for _ in 0..20 {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn write_line(out: &mut impl Write, v: &Value) -> Result<(), String> {
    let text = serde_json::to_string(v).map_err(|e| format!("failed to serialize a JSON-RPC message: {e}"))?;
    writeln!(out, "{text}").and_then(|_| out.flush()).map_err(|e| format!("failed to write a JSON-RPC message: {e}"))
}

/// The driver's answer to request `id`. Its notifications go on to the client, a request of its
/// own is declined, and an answer to anything else is dropped. `Err`: no answer will come.
fn answer(driver: &mut impl BufRead, driver_in: &mut impl Write, client: &mut impl Write, id: &Value) -> Result<Value, String> {
    loop {
        let line = match cpt_client::files::read_line_at_most(driver, MAX_DRIVER_LINE_BYTES) {
            Ok(Some(l)) => l,
            Ok(None) => return Err("cua-driver ended".into()),
            Err(e) => return Err(format!("cua-driver cannot be read: {e}")),
        };
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&line).map_err(|e| format!("cua-driver wrote invalid JSON: {e}"))?;
        match (v.get("method").is_some(), v.get("id").filter(|i| !i.is_null())) {
            (true, None) => write_line(client, &v)?,
            (true, Some(theirs)) => write_line(driver_in, &json_error(theirs.clone(), ERR_METHOD_NOT_FOUND, "cpt-gui answers no requests"))?,
            (false, Some(theirs)) if theirs == id && (v.get("result").is_some() || v.get("error").is_some()) => return Ok(v),
            (false, _) => {}
        }
    }
}

fn run(cfg: &Config) -> Result<(), String> {
    let driver = resolve_driver(cfg)?;
    let mut cmd = Command::new(&driver);
    cmd.arg("mcp").arg("--pid").arg(cfg.pid.to_string());
    if cfg.allow_foreground {
        // Without it the driver itself refuses what the flag here permits.
        cmd.arg("--foreground");
    }
    if cfg.allow_capture_prompt {
        cmd.env(CAPTURE_PROMPT_ENV, "1");
    } else {
        cmd.env_remove(CAPTURE_PROMPT_ENV);
    }
    cmd.envs(DRIVER_ENV.iter().copied()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    let mut child = cmd.spawn().map_err(|e| format!("failed to start {}: {e}", driver.display()))?;

    let mut child_in = child.stdin.take().ok_or_else(|| "cua-driver stdin pipe unavailable".to_owned())?;
    let child_out = child.stdout.take().ok_or_else(|| "cua-driver stdout pipe unavailable".to_owned())?;
    let mut child_reader = BufReader::new(child_out);

    let stdin = std::io::stdin();
    let mut client_reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut client_out = stdout.lock();

    let mut used = cfg.count_file.clone().map_or(Used::Here(0), Used::Shared);

    let result = loop {
        let line = match cpt_client::files::read_line_at_most(&mut client_reader, MAX_CLIENT_LINE_BYTES) {
            Ok(Some(l)) => l,
            Ok(None) => break Ok(()),
            Err(e) => break Err(format!("client input error: {e}")),
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(Value::Object(map)) => Value::Object(map),
            Ok(Value::Array(_)) => {
                write_line(&mut client_out, &json_error(Value::Null, ERR_INVALID_REQUEST, "JSON-RPC batches are not supported"))?;
                continue;
            }
            Ok(_) => {
                write_line(&mut client_out, &json_error(Value::Null, ERR_INVALID_REQUEST, "JSON-RPC message must be an object"))?;
                continue;
            }
            Err(e) => {
                write_line(&mut client_out, &json_error(Value::Null, ERR_PARSE_ERROR, format!("invalid JSON: {e}")))?;
                continue;
            }
        };

        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = match msg.get("id") {
            Some(v @ (Value::String(_) | Value::Number(_))) => v.clone(),
            None if method.starts_with("notifications/") => {
                if let Err(e) = write_line(&mut child_in, &msg) {
                    break Err(e);
                }
                continue;
            }
            // Without an id nobody could be told what became of it: it does not reach the driver.
            _ => {
                write_line(&mut client_out, &json_error(Value::Null, ERR_INVALID_REQUEST, "a request needs an id (a string or a number)"))?;
                continue;
            }
        };
        if method.is_empty() {
            // An answer to a request: cpt-gui passes none on, so nothing waits for it.
            continue;
        }

        let mut may_change = false;
        if method == "tools/call" {
            let params = msg.get("params").unwrap_or(&Value::Null);
            let tool = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").unwrap_or(&Value::Null);
            let n = changes(tool, args);
            may_change = n > 0;
            let refused = if !cfg.allow_foreground && requests_foreground(tool, args) {
                Some("cpt-gui refused foreground/focus request (restart with --allow-foreground to permit)".to_owned())
            } else if may_change && cfg.read_only {
                Some(format!("cpt-gui is in --read-only mode: '{tool}' with these arguments is not known to only observe"))
            } else if tool == "run_script" {
                Some("cpt-gui refuses run_script: the actions of a script cannot be counted".to_owned())
            } else if may_change {
                used.take(cfg.pid, n, cfg.max_actions).err()
            } else {
                None
            };
            if let Some(why) = refused {
                write_line(&mut client_out, &tool_error(id, why))?;
                continue;
            }
        }

        let reply = write_line(&mut child_in, &msg).and_then(|()| answer(&mut child_reader, &mut child_in, &mut client_out, &id));
        let mut reply = match reply {
            Ok(v) => v,
            // The app may have been changed. An error would say it was not: say nothing and end.
            Err(e) if may_change => break Err(format!("{e} during a call that may have changed the app; look at its state before asking again")),
            Err(e) => {
                let _ = write_line(&mut client_out, &json_error(id, ERR_DRIVER_DISCONNECTED, format!("{e}; nothing was changed by this call")));
                break Ok(());
            }
        };

        if method == "tools/call" {
            explain_no_picture(&mut reply, cfg);
        }
        if method == "initialize" {
            if let Some(res) = reply.get_mut("result").and_then(Value::as_object_mut) {
                res.insert("serverInfo".into(), json!({ "name": "cpt-gui", "version": env!("CARGO_PKG_VERSION") }));
                let base = res.get("instructions").and_then(Value::as_str).unwrap_or("").to_owned();
                res.insert("instructions".into(), json!(format!("{base}{}", scope_note(cfg))));
            }
        }

        write_line(&mut client_out, &reply)?;
    };

    drop(child_in);
    shutdown_child(child);
    result
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = match parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cpt-gui: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(&cfg) {
        eprintln!("cpt-gui: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_observation_counts_as_none() {
        for (tool, args, n) in [
            ("computer", json!({}), 0),
            ("computer", Value::Null, 0),
            ("computer", json!({ "view": 3, "actions": [] }), 0),
            ("computer", json!({ "actions": [{ "kind": "click" }, { "kind": "wait" }] }), 2),
            ("computer", json!({ "actions": { "kind": "click" } }), 1),
            ("computer", json!({ "query": "Save|Open", "max_width": 800, "wait_ms": 100 }), 0),
            ("computer", json!({ "window": 7 }), 1),
            ("computer", json!({ "click": [1, 2] }), 1),
            ("computer", json!("click"), 1),
            ("get_window_state", json!({ "window_id": 1 }), 0),
            ("click", json!({ "x": 10, "y": 20 }), 1),
            ("type_text", json!({ "text": "hi" }), 1),
            ("run_steps", json!({ "steps": [{ "click": {} }, { "hotkey": {} }, {}] }), 3),
            ("apps", json!({}), 0),
            ("apps", json!({ "launch": "Mail" }), 1),
            ("a_tool_of_tomorrow", json!({}), 1),
            ("", json!({}), 1),
        ] {
            assert_eq!(changes(tool, &args), n, "{tool} {args}");
        }
    }

    #[test]
    fn foreground_is_found_wherever_it_is_asked() {
        for (tool, args) in [
            ("bring_to_front", json!({})),
            ("click", json!({ "delivery_mode": "foreground" })),
            ("run_steps", json!({ "foreground_fallback": true, "steps": [] })),
            ("run_steps", json!({ "steps": [{ "tool": "click", "args": { "delivery_mode": "foreground" } }] })),
            ("run_steps", json!({ "steps": [{ "bring_to_front": {} }] })),
            ("run_steps", json!({ "steps": [{ "tool": "bring_to_front" }] })),
            ("apps", json!({ "select": 1, "focus": true })),
        ] {
            assert!(requests_foreground(tool, &args), "{tool} {args}");
        }
        assert!(!requests_foreground("click", &json!({ "delivery_mode": "background", "focus": false })));
        assert!(!requests_foreground("type_text", &json!({ "text": "bring_to_front" })));
    }
}
