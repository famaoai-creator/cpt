//! `cpt-gui`: an out-of-core, fail-closed, non-replaying MCP stdio proxy around MIT `cua-driver`.
//!
//! It locks `cua-driver mcp --pid <PID>` to one exact process and enforces local guardrails
//! before any JSON-RPC `tools/call` reaches the driver:
//! * `--read-only`: allows observation calls and refuses non-empty `actions` / `steps`.
//! * `--allow-foreground`: refuses `focus: true` / `foreground: true` unless explicitly opted in.
//! * `--max-actions <N>`: caps total mutating actions forwarded in this session (default 50).
//! * Non-replaying: if `cua-driver` disconnects mid-call, returns `-32002` and exits instead of
//!   restarting or replaying a possibly executed GUI action.
#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const MAX_CLIENT_LINE_BYTES: u64 = 4 << 20;
const MAX_DRIVER_LINE_BYTES: u64 = 16 << 20;
const DEFAULT_MAX_ACTIONS: usize = 50;
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_PARSE_ERROR: i64 = -32700;
const ERR_DRIVER_DISCONNECTED: i64 = -32002;

#[derive(Debug)]
struct Config {
    pid: u32,
    driver: Option<PathBuf>,
    read_only: bool,
    text_only: bool,
    allow_foreground: bool,
    max_actions: usize,
}

fn usage() -> String {
    "usage: cpt-gui --pid <PID> [--driver <abs-path>] [--read-only] [--text-only] [--max-actions N] [--allow-foreground]".to_owned()
}

fn parse_args(args: &[String]) -> Result<Config, String> {
    let mut pid: Option<u32> = None;
    let mut driver: Option<PathBuf> = None;
    let mut read_only = false;
    let mut text_only = false;
    let mut allow_foreground = false;
    let mut max_actions = DEFAULT_MAX_ACTIONS;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--read-only" => read_only = true,
            "--text-only" => text_only = true,
            "--allow-foreground" => allow_foreground = true,
            "--pid" => {
                i += 1;
                let v = args.get(i).ok_or_else(usage)?;
                let parsed: u32 = v.parse().map_err(|_| format!("invalid --pid {v:?}: expected a positive integer"))?;
                if parsed == 0 {
                    return Err("invalid --pid 0: PID must be greater than zero".to_owned());
                }
                pid = Some(parsed);
            }
            "--driver" => {
                i += 1;
                let v = args.get(i).ok_or_else(usage)?;
                let p = PathBuf::from(v);
                if !p.is_absolute() || !p.is_file() {
                    return Err(format!("invalid --driver {}: must be an existing absolute file path", p.display()));
                }
                driver = Some(p);
            }
            "--max-actions" => {
                i += 1;
                let v = args.get(i).ok_or_else(usage)?;
                max_actions = v.parse().map_err(|_| format!("invalid --max-actions {v:?}: expected a non-negative integer"))?;
            }
            "--help" | "-h" => return Err(usage()),
            other => return Err(format!("unknown flag {other}\n{}", usage())),
        }
        i += 1;
    }

    Ok(Config { pid: pid.ok_or_else(usage)?, driver, read_only, text_only, allow_foreground, max_actions })
}

fn resolve_driver(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    let path_env = std::env::var_os("PATH").ok_or_else(|| "PATH is not set and --driver was not provided".to_owned())?;
    cpt_client::platform::find_on("cua-driver", &path_env)
        .ok_or_else(|| "cua-driver was not found on PATH (pass --driver <abs-path> or install cua-driver)".to_owned())
}

fn count_actions(args: &Value) -> usize {
    let len_of = |key: &str| args.get(key).and_then(Value::as_array).map_or(0, Vec::len);
    len_of("actions").saturating_add(len_of("steps"))
}

fn requests_foreground(args: &Value) -> bool {
    let flag_true = |v: &Value| v.get("focus").and_then(Value::as_bool) == Some(true) || v.get("foreground").and_then(Value::as_bool) == Some(true);
    if flag_true(args) {
        return true;
    }
    for key in ["actions", "steps"] {
        if let Some(items) = args.get(key).and_then(Value::as_array) {
            if items.iter().any(flag_true) {
                return true;
            }
        }
    }
    false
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
    let text = serde_json::to_string(v).map_err(|e| format!("failed to serialize JSON-RPC response: {e}"))?;
    writeln!(out, "{text}").and_then(|_| out.flush()).map_err(|e| format!("failed to write stdout: {e}"))
}

fn run(cfg: &Config) -> Result<(), String> {
    let driver = resolve_driver(cfg.driver.as_deref())?;
    let mut cmd = Command::new(&driver);
    cmd.arg("mcp").arg("--pid").arg(cfg.pid.to_string());
    if cfg.text_only {
        cmd.arg("--text-only");
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    let mut child = cmd.spawn().map_err(|e| format!("failed to start {}: {e}", driver.display()))?;

    let mut child_in = child.stdin.take().ok_or_else(|| "cua-driver stdin pipe unavailable".to_owned())?;
    let child_out = child.stdout.take().ok_or_else(|| "cua-driver stdout pipe unavailable".to_owned())?;
    let mut child_reader = BufReader::new(child_out);

    let stdin = std::io::stdin();
    let mut client_reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut client_out = stdout.lock();

    let mut actions_used: usize = 0;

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

        let id = msg.get("id").filter(|v| !v.is_null()).cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");

        if method == "tools/call" {
            let args = msg.get("params").and_then(|p| p.get("arguments")).unwrap_or(&Value::Null);
            let n = count_actions(args);
            if let Some(req_id) = id.as_ref() {
                if cfg.read_only && n > 0 {
                    write_line(&mut client_out, &tool_error(req_id.clone(), "cpt-gui is in --read-only mode: mutating actions/steps are refused"))?;
                    continue;
                }
                if !cfg.allow_foreground && requests_foreground(args) {
                    write_line(
                        &mut client_out,
                        &tool_error(req_id.clone(), "cpt-gui refused foreground/focus request (restart with --allow-foreground to permit)"),
                    )?;
                    continue;
                }
                if n > 0 && actions_used.saturating_add(n) > cfg.max_actions {
                    write_line(
                        &mut client_out,
                        &tool_error(req_id.clone(), format!("cpt-gui action budget exceeded ({actions_used}/{}, requested {n})", cfg.max_actions)),
                    )?;
                    continue;
                }
                actions_used = actions_used.saturating_add(n);
            }
        }

        let serialized = serde_json::to_string(&msg).map_err(|e| format!("failed to serialize message: {e}"))?;
        if let Err(e) = writeln!(child_in, "{serialized}").and_then(|_| child_in.flush()) {
            if let Some(req_id) = id {
                let _ = write_line(
                    &mut client_out,
                    &json_error(
                        req_id,
                        ERR_DRIVER_DISCONNECTED,
                        format!("cua-driver disconnected during call ({e}); do not replay blindly — re-observe state first"),
                    ),
                );
            }
            break Ok(());
        }

        let Some(req_id) = id else {
            // Notification: no response expected.
            continue;
        };

        let reply_line = match cpt_client::files::read_line_at_most(&mut child_reader, MAX_DRIVER_LINE_BYTES) {
            Ok(Some(l)) => l,
            Ok(None) => {
                let _ = write_line(
                    &mut client_out,
                    &json_error(req_id, ERR_DRIVER_DISCONNECTED, "cua-driver disconnected during call; do not replay blindly — re-observe state first"),
                );
                break Ok(());
            }
            Err(e) => {
                let _ = write_line(
                    &mut client_out,
                    &json_error(
                        req_id,
                        ERR_DRIVER_DISCONNECTED,
                        format!("cua-driver read failed during call ({e}); do not replay blindly — re-observe state first"),
                    ),
                );
                break Ok(());
            }
        };

        let mut reply: Value = match serde_json::from_str(&reply_line) {
            Ok(v) => v,
            Err(e) => {
                let _ = write_line(
                    &mut client_out,
                    &json_error(
                        req_id,
                        ERR_DRIVER_DISCONNECTED,
                        format!("cua-driver returned invalid JSON ({e}); do not replay blindly — re-observe state first"),
                    ),
                );
                break Ok(());
            }
        };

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
