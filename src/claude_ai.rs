//! A compartment's claude.ai connectors used from a session of another LLM (Codex, Devin, ...):
//! cpt runs the compartment's own Claude sign-in headless, lets it call exactly one connector
//! tool, and hands back the tool's raw result, never a model's summary of it. Kyberion's
//! hosted tools, kept to one compartment's sign-in.
//!
//! * The run loads no settings of the person's or the compartment's (`--setting-sources
//!   project` in an empty folder), refuses every tool not named (`--permission-mode
//!   dontAsk`) and also disallows the built-ins that write, run, fetch or schedule.
//! * The answer is taken from the transcript (`stream-json`) and kept only if the one call
//!   was made, to that tool, with exactly the arguments asked for, and did not fail.
//! * Listing a connector's tools reads them from the run's start (its `init` record): the
//!   model is asked only to reply, and may call no tool.
//! * Claude Code connects claude.ai connectors in the background; the run waits for them
//!   (`MCP_CONNECTION_NONBLOCKING=false`), or its first turn would not see them.
//!
//! * Only tools that read: a call through cpt has no person to approve it (in a Claude
//!   session the person approves each connector call), so a tool whose name has a verb
//!   that changes something, or no verb cpt knows, is refused ([`reads`]).
//!
//! The arguments and the result pass through Claude, so the label must allow `claude` as
//! well as the connector (`claude-ai:<name>`); [`crate::mcp`] checks both and records each
//! call in the audit log.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The model of the headless run: it only copies arguments.
pub const MODEL: &str = "haiku";

/// How long one run may take.
pub const LIMIT: Duration = Duration::from_secs(170);

/// Built-ins that write, execute, schedule, message or reach the network: refused on top
/// of `dontAsk`.
const DISALLOWED: &[&str] = &[
    "Bash", "Edit", "Write", "MultiEdit", "NotebookEdit", "Read", "Glob", "Grep", "WebFetch", "WebSearch", "Task", "Agent", "Skill",
    "Workflow", "SendMessage", "PushNotification", "RemoteTrigger", "CronCreate", "CronDelete", "ScheduleWakeup", "Monitor",
    "EnterWorktree", "TodoWrite",
];

/// Verbs of tools that change something: they win over a reading verb.
const WRITES: &[&str] = &[
    "create", "update", "delete", "remove", "send", "post", "write", "edit", "modify", "set", "add", "move", "rename", "upload",
    "share", "unshare", "publish", "archive", "trash", "reply", "comment", "invite", "schedule", "cancel", "approve", "reject",
    "merge", "close", "open", "assign", "label", "mark", "batch", "import", "insert", "replace", "patch", "put", "submit",
    "execute", "run", "start", "stop", "transfer", "pay", "forward", "draft", "save", "apply", "accept", "decline", "book",
    "subscribe", "unsubscribe", "enable", "disable", "grant", "revoke", "react", "pin", "unpin", "copy", "duplicate", "restore",
    "resolve", "watch", "unwatch", "export", "sync", "trigger", "notify", "deploy", "install", "uninstall", "fill", "sign",
];

/// Verbs of tools that only read.
const READS: &[&str] = &[
    // Not "query" or "check": a database's query runs any statement, a "check" may act.
    "get", "list", "search", "read", "fetch", "find", "view", "describe", "show", "lookup", "guide", "count",
    "download", "preview", "inspect", "browse", "retrieve", "summarize", "profile", "whoami", "status", "info", "details",
];

/// The words of a tool name: snake_case and camelCase split, lower case.
fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' || c == '.' {
            out.push(std::mem::take(&mut cur));
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    out.push(cur);
    out.retain(|w| !w.is_empty());
    out
}

/// Whether the tool (`mcp__<server>__<tool>` or its short name) only reads: a reading verb
/// and no changing one.
pub fn reads(tool: &str) -> bool {
    let short = tool.rsplit("__").next().unwrap_or(tool);
    let w = words(short);
    !w.iter().any(|x| WRITES.contains(&x.as_str())) && w.iter().any(|x| READS.contains(&x.as_str()))
}

fn word(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The MCP server name Claude Code gives a claude.ai connector named `display`
/// (`Claude Docs` → `claude_ai_Claude_Docs`): every character other than a letter, digit,
/// `_` or `-` becomes `_`.
pub fn server_name(display: &str) -> String {
    let n: String = display.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    format!("claude_ai_{n}")
}

/// The connection name a label allows for it: `claude-ai:<Name>`.
pub fn allow_name(server: &str) -> String {
    format!("claude-ai:{}", server.strip_prefix("claude_ai_").unwrap_or(server))
}

/// The connector of `list` that `wanted` names (its display name, its server or allow
/// name, compared by letters and digits without case).
pub fn find<'a>(list: &'a [crate::mcp_find::ClaudeAiConnector], wanted: &str) -> Option<&'a crate::mcp_find::ClaudeAiConnector> {
    let w = wanted.trim();
    let w = w.strip_prefix("claude-ai:").or_else(|| w.strip_prefix("claude_ai_")).unwrap_or(w);
    let key = crate::label::connector_key(w);
    list.iter().find(|c| !key.is_empty() && crate::label::connector_key(&c.name) == key)
}

/// `mcp__<server>__<tool>`, from the tool's short or full name; it must be the server's.
pub fn tool_of(server: &str, tool: &str) -> Result<String, String> {
    let full = if tool.starts_with("mcp__") { tool.to_owned() } else { format!("mcp__{server}__{tool}") };
    let short = full.strip_prefix(&format!("mcp__{server}__")).ok_or_else(|| format!("tool {tool:?} is not a tool of {}", allow_name(server)))?;
    if word(short) {
        Ok(full)
    } else {
        Err(format!("tool {tool:?}: letters, digits and _"))
    }
}

fn hardening(allowed: &[&str], turns: u32) -> Vec<String> {
    let mut a: Vec<String> = ["--model", MODEL, "--max-turns", &turns.to_string(), "--setting-sources", "project", "--permission-mode", "dontAsk", "--allowedTools"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(allowed.iter().map(|s| s.to_string()));
    a.push("--disallowedTools".into());
    a.extend(DISALLOWED.iter().map(|s| s.to_string()));
    a.extend(["--output-format", "stream-json", "--verbose", "--no-session-persistence"].iter().map(|s| s.to_string()));
    a
}

/// The run that calls `tool` once with `args`.
pub fn call_argv(tool: &str, args: &Value) -> Vec<String> {
    let prompt = format!(
        "Call the tool {tool} (if it is not loaded yet, load it first with ToolSearch, query \"select:{tool}\").\nCall it exactly \
         once with exactly these arguments, copied verbatim, and nothing else:\n{args}\nDo not call any other tool. Do not summarize the result. Reply DONE."
    );
    let mut a = vec!["-p".to_owned(), prompt];
    // ToolSearch loads a deferred tool; parse_call ignores its calls.
    a.extend(hardening(&[tool, "ToolSearch"], 4));
    // The session is kept until the run ends, so an answer saved to a file is still there to
    // read back; `run` then removes what the run left.
    a.retain(|x| x != "--no-session-persistence");
    a
}

/// The run that lists the connectors' tools: they are in its `init` record; the model may
/// call nothing (one turn).
pub fn tools_argv() -> Vec<String> {
    let mut a = vec!["-p".to_owned(), "Reply DONE and call no tool.".to_owned()];
    a.extend(hardening(&["ToolSearch"], 1));
    a
}

fn records(stdout: &str) -> Vec<Value> {
    stdout.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Every tool_use of the transcript: (id, name, input).
fn uses(list: &[Value]) -> Vec<(String, String, Value)> {
    let mut out: Vec<(String, String, Value)> = Vec::new();
    for r in list.iter().filter(|r| r["type"] == "assistant") {
        for b in r["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use") {
            let id = b["id"].as_str().unwrap_or_default().to_owned();
            out.retain(|(i, _, _)| *i != id);
            out.push((id, b["name"].as_str().unwrap_or_default().to_owned(), b["input"].clone()));
        }
    }
    out
}

fn results<'a>(list: &'a [Value], id: &str) -> Vec<&'a Value> {
    list.iter()
        .filter(|r| r["type"] == "user")
        .flat_map(|r| r["message"]["content"].as_array().into_iter().flatten())
        .filter(|b| b["type"] == "tool_result" && b["tool_use_id"] == id)
        .collect()
}

/// What the run cost, when it says.
pub fn cost(stdout: &str) -> Option<f64> {
    records(stdout).iter().find(|r| r["type"] == "result").and_then(|r| r["total_cost_usd"].as_f64())
}

/// The raw content of the one call of `tool` with `args`; an error if the run did anything else.
pub fn parse_call(stdout: &str, tool: &str, args: &Value) -> Result<Value, String> {
    let list = records(stdout);
    let calls: Vec<_> = uses(&list).into_iter().filter(|(_, n, _)| n != "ToolSearch").collect();
    let [(id, name, input)] = calls.as_slice() else {
        return Err(format!("the run made {} connector calls, not one: nothing is kept", calls.len()));
    };
    if name != tool {
        return Err(format!("the run called {name}, not {tool}: nothing is kept"));
    }
    if input != args {
        return Err("the run changed the arguments: nothing is kept".into());
    }
    let block = results(&list, id).into_iter().next().ok_or("the call has no result")?;
    if block["is_error"] == true {
        return Err(format!("the connector failed: {}", text_of(&block["content"]).chars().take(500).collect::<String>()));
    }
    Ok(match &block["content"] {
        Value::Array(a) => Value::Array(a.clone()),
        other => json!([{ "type": "text", "text": text_of(other) }]),
    })
}

pub fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        other => other.to_string(),
    }
}

/// The tools of `server` named at the run's start, and the connector's status there
/// (`init`'s `mcp_servers`); an error if the run called a tool.
pub fn parse_tools(stdout: &str, server: &str) -> Result<(Vec<String>, Option<String>), String> {
    let list = records(stdout);
    if let Some((_, name, _)) = uses(&list).into_iter().next() {
        return Err(format!("the listing called {name}: nothing is kept"));
    }
    let init = list.iter().find(|r| r["type"] == "system" && r["subtype"] == "init").ok_or("the run did not start")?;
    let prefix = format!("mcp__{server}__");
    let mut names: Vec<String> = init["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|n| n.starts_with(&prefix) && word(&n[prefix.len()..]))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    let display = format!("claude.ai {}", server.strip_prefix("claude_ai_").unwrap_or(server).replace('_', " "));
    let status = init["mcp_servers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["name"].as_str().is_some_and(|n| n.replace(['_', '-'], " ").eq_ignore_ascii_case(&display)))
        .and_then(|m| m["status"].as_str())
        .map(str::to_owned);
    Ok((names, status))
}

/// Before running the compartment's Claude: it has signed in, it defines no MCP servers of its
/// own (they would start outside any sandbox: this run cannot use --strict-mcp-config,
/// which drops the claude.ai connectors too), and a fresh empty folder to run in.
fn start_checks(agent_home: &Path) -> Result<PathBuf, String> {
    if !agent_home.is_dir() {
        return Err("the compartment has not signed in to Claude here: a person adds 'claude' to its label's allow if needed, runs cpt run --llm claude in it, then /login".into());
    }
    crate::run::own_mcp_servers(agent_home)?;
    crate::platform::fresh_private_dir("cpt-claude-ai").map_err(|e| format!("cannot make a temp folder: {e}"))
}

/// The claude.ai connectors of the compartment's sign-in (`claude mcp list`; no model).
pub fn connectors(claude: &Path, agent_home: &Path) -> Result<Vec<crate::mcp_find::ClaudeAiConnector>, String> {
    let empty = start_checks(agent_home)?;
    let mut c = std::process::Command::new(claude);
    c.args(["mcp", "list"]).current_dir(&empty);
    for (k, _) in std::env::vars() {
        if crate::run::INHERITED_PREFIXES.iter().any(|p| k.starts_with(p)) {
            c.env_remove(&k);
        }
    }
    c.env("CLAUDE_CONFIG_DIR", agent_home);
    let o = crate::runtime::output_within(c, Duration::from_secs(120));
    let _ = std::fs::remove_dir_all(&empty);
    let o = o?;
    let list = crate::mcp_find::claude_ai_connectors(&String::from_utf8_lossy(&o.stdout));
    if list.is_empty() && !o.status.success() {
        return Err(format!("claude mcp list failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr).trim().chars().take(300).collect::<String>()));
    }
    Ok(list)
}

/// Run the compartment's Claude (`agent_home`, its `CLAUDE_CONFIG_DIR`) with `argv` in an
/// empty folder, without the environment's LLM settings. Its stdout.
/// The run's output with each tool answer the agent spilled to a file (as its adapter
/// tells) put back in place of the agent's note.
fn unspill(stdout: &str, agent_home: &Path) -> String {
    let Some(adapter) = crate::adapter::for_agent(crate::connect::Agent::Claude) else { return stdout.to_owned() };
    stdout
        .lines()
        .map(|line| {
            let Ok(mut r) = serde_json::from_str::<Value>(line) else { return line.to_owned() };
            let mut changed = false;
            if let Some(blocks) = r["message"]["content"].as_array_mut() {
                for b in blocks.iter_mut().filter(|b| b["type"] == "tool_result") {
                    if let Ok(Some(body)) = crate::adapter::read_spilled(adapter, &text_of(&b["content"]), agent_home) {
                        b["content"] = json!([{ "type": "text", "text": body }]);
                        changed = true;
                    }
                }
            }
            if changed { r.to_string() } else { line.to_owned() }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a run in `cwd` left in the sign-in's folder: its project folder (its transcript and
/// saved answers), named after the run's own temporary folder.
fn forget_run(agent_home: &Path, cwd: &Path) {
    let Some(mark) = cwd.file_name().and_then(|n| n.to_str()) else { return };
    let Ok(dirs) = std::fs::read_dir(agent_home.join("projects")) else { return };
    for d in dirs.flatten() {
        if d.file_name().to_str().is_some_and(|n| n.ends_with(mark)) {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
}

pub fn run(claude: &Path, agent_home: &Path, argv: &[String]) -> Result<String, String> {
    let empty = start_checks(agent_home)?;
    let mut c = std::process::Command::new(claude);
    c.args(argv).current_dir(&empty).stdin(std::process::Stdio::null());
    for (k, _) in std::env::vars() {
        if crate::run::INHERITED_PREFIXES.iter().any(|p| k.starts_with(p)) {
            c.env_remove(&k);
        }
    }
    c.env("CLAUDE_CONFIG_DIR", agent_home).env("MCP_CONNECTION_NONBLOCKING", "false");
    let o = crate::runtime::output_within(c, LIMIT);
    let o = o.map(|o| (String::from_utf8_lossy(&o.stdout).into_owned(), o));
    // Answers the agent saved to files (too large to pass on) are read back into the run's
    // output, then everything the run left in the sign-in's folder goes: the compartment's data
    // does not stay behind there.
    let o = o.map(|(out, o)| (unspill(&out, agent_home), o));
    forget_run(agent_home, &empty);
    let _ = std::fs::remove_dir_all(&empty);
    let (out, o) = o?;
    if out.trim().is_empty() && !o.status.success() {
        return Err(format!("claude stopped ({}): {}", o.status, String::from_utf8_lossy(&o.stderr).trim().chars().take(500).collect::<String>()));
    }
    Ok(out)
}
