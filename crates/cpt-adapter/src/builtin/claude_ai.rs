//! claude.ai's connectors of a compartment's Claude sign-in, read from a session of another
//! LLM (Codex, Devin, ...): cpt runs the compartment's own Claude headless, lets it call
//! exactly one connector tool, and hands back the tool's raw result, never a model's summary
//! of it.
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
//! * The connectors themselves are listed with `claude mcp list` (no model).
//! * Only tools that read: a tool whose name has a verb that changes something, or no verb
//!   this knows, is marked as not read-only ([`reads`]), and cpt does not call it.
//!
//! The arguments and the result pass through Claude, so the label must allow `claude` as
//! well as the connector (`claude-ai:<name>`); cpt checks both and records each call.

use crate::hosted::{key, text_of, Answer, Called, Connector, Hosted, Op, RunOut, Step, Tool};
use crate::{Adapter, CLAUDE_AI};
use serde_json::{json, Value};

/// The model of the headless run: it only copies arguments.
pub const MODEL: &str = "haiku";

/// What cpt needs to reach them.
pub fn hosted() -> Hosted {
    Hosted {
        kind: CLAUDE_AI.into(),
        noun: "claude.ai connector".into(),
        provider: "Anthropic".into(),
        home_var: "CLAUDE_CONFIG_DIR".into(),
        env: vec![("MCP_CONNECTION_NONBLOCKING".into(), "false".into())],
        signed_in: String::new(),
        guard: crate::strings(&[".claude.json", "settings.json"]),
        // Its project folder (the transcript and saved answers), named after the run's folder.
        leftovers: crate::strings(&["projects"]),
        session: None,
        limit_secs: 170,
        model_per_call: true,
        read_only_by: "its name shows it only reads (get, list, search, read, ...; nothing that creates, sends, updates or deletes)".into(),
    }
}

/// Built-ins that write, execute, schedule, message or reach the network: refused on top
/// of `dontAsk`.
const DISALLOWED: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Read",
    "Glob",
    "Grep",
    "WebFetch",
    "WebSearch",
    "Task",
    "Agent",
    "Skill",
    "Workflow",
    "SendMessage",
    "PushNotification",
    "RemoteTrigger",
    "CronCreate",
    "CronDelete",
    "ScheduleWakeup",
    "Monitor",
    "EnterWorktree",
    "TodoWrite",
];

/// Verbs of tools that change something: they win over a reading verb.
const WRITES: &[&str] = &[
    "create",
    "update",
    "delete",
    "remove",
    "send",
    "post",
    "write",
    "edit",
    "modify",
    "set",
    "add",
    "move",
    "rename",
    "upload",
    "share",
    "unshare",
    "publish",
    "archive",
    "trash",
    "reply",
    "comment",
    "invite",
    "schedule",
    "cancel",
    "approve",
    "reject",
    "merge",
    "close",
    "open",
    "assign",
    "label",
    "mark",
    "batch",
    "import",
    "insert",
    "replace",
    "patch",
    "put",
    "submit",
    "execute",
    "run",
    "start",
    "stop",
    "transfer",
    "pay",
    "forward",
    "draft",
    "save",
    "apply",
    "accept",
    "decline",
    "book",
    "subscribe",
    "unsubscribe",
    "enable",
    "disable",
    "grant",
    "revoke",
    "react",
    "pin",
    "unpin",
    "copy",
    "duplicate",
    "restore",
    "resolve",
    "watch",
    "unwatch",
    "export",
    "sync",
    "trigger",
    "notify",
    "deploy",
    "install",
    "uninstall",
    "fill",
    "sign",
];

/// Verbs of tools that only read.
const READS: &[&str] = &[
    // Not "query" or "check": a database's query runs any statement, a "check" may act.
    "get",
    "list",
    "search",
    "read",
    "fetch",
    "find",
    "view",
    "describe",
    "show",
    "lookup",
    "guide",
    "count",
    "download",
    "preview",
    "inspect",
    "browse",
    "retrieve",
    "summarize",
    "profile",
    "whoami",
    "status",
    "info",
    "details",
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
    format!("{CLAUDE_AI}:{}", server.strip_prefix("claude_ai_").unwrap_or(server))
}

/// The claude.ai connectors in `claude mcp list`'s answer (`claude.ai <Name>: <url> - <status>`).
pub fn connectors(answer: &str) -> Vec<Connector> {
    answer
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("claude.ai ")?;
            let (name, after) = rest.split_once(": ")?;
            let status = after.rsplit_once(" - ").map_or("", |(_, s)| s);
            Some(Connector {
                id: name.to_owned(),
                name: name.to_owned(),
                allow: allow_name(&server_name(name)),
                connected: status.contains("Connected") || status.contains('✔') || status.contains('✓'),
                vendor_own: false,
            })
        })
        .collect()
}

/// The connector of `list` that `wanted` names (its display name, its server or allow
/// name, compared by letters and digits without case).
pub fn find<'a>(list: &'a [Connector], wanted: &str) -> Option<&'a Connector> {
    let w = wanted.trim();
    let w = w.strip_prefix("claude-ai:").or_else(|| w.strip_prefix("claude_ai_")).unwrap_or(w);
    let k = key(w);
    list.iter().find(|c| !k.is_empty() && key(&c.name) == k)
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
    let mut a: Vec<String> =
        ["--model", MODEL, "--max-turns", &turns.to_string(), "--setting-sources", "project", "--permission-mode", "dontAsk", "--allowedTools"]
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
    // read back; cpt then removes what the run left (`leftovers`).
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

/// The raw content of the one call of `tool` with `args`; an error if the run did anything
/// else, or the connector failed.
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

/// A run's stdout, or why it gave none.
fn stdout_of(v: &Value, what: &str) -> Result<String, String> {
    let r = RunOut::of(v);
    if r.stdout.trim().is_empty() && !r.ok() {
        return Err(format!("{what} stopped ({}): {}", r.code.map_or("killed".to_owned(), |c| format!("exit {c}")), r.why(500)));
    }
    Ok(r.stdout.to_owned())
}

/// The connector `wanted` names, from the first step's `claude mcp list`.
fn the_connector(listed: &Value, wanted: &str) -> Result<Connector, String> {
    let list = connectors(&stdout_of(listed, "claude mcp list")?);
    find(&list, wanted).cloned().ok_or_else(|| {
        let names: Vec<&str> = list.iter().map(|c| c.name.as_str()).collect();
        format!("'{wanted}' is not a claude.ai connector of this compartment's Claude sign-in (it has: {})", names.join(", "))
    })
}

fn list_step() -> Step {
    Step::Run { argv: crate::strings(&["mcp", "list"]) }
}

/// The next step of `op` (see [`crate::hosted`]).
pub fn step(adapter: &dyn Adapter, op: &Op, so_far: &[Value]) -> Result<Step, String> {
    let done = |answer| Ok(Step::Done { answer });
    match (op, so_far) {
        (Op::List, []) | (Op::Tools { .. }, []) | (Op::Find { .. }, []) => Ok(list_step()),
        (Op::List, [listed]) => {
            let out = stdout_of(listed, "claude mcp list")?;
            done(Answer::Connectors { connectors: connectors(&out) })
        }
        (Op::Tools { connector }, [listed]) => {
            the_connector(listed, connector)?;
            Ok(Step::Run { argv: tools_argv() })
        }
        (Op::Tools { connector }, [listed, run]) => {
            let c = the_connector(listed, connector)?;
            let server = server_name(&c.name);
            let (names, status) = parse_tools(&stdout_of(run, "claude")?, &server)?;
            let prefix = format!("mcp__{server}__");
            let tools =
                names.into_iter().map(|n| Tool { shown: n[prefix.len()..].to_owned(), read_only: reads(&n), name: n, description: String::new() }).collect();
            done(Answer::Tools { connector: c, tools, status })
        }
        (Op::Find { connector, tool }, [listed]) => {
            let c = the_connector(listed, connector)?;
            let full = tool_of(&server_name(&c.name), tool)?;
            let shown = full.rsplit("__").next().unwrap_or(&full).to_owned();
            done(Answer::Found { connector: c, tool: Tool { read_only: reads(&full), shown, name: full, description: String::new() } })
        }
        // The tool is the connector's, whoever asked: the run may call only it.
        (Op::Call { connector, tool, args }, []) => Ok(Step::Run { argv: call_argv(&tool_of(&server_name(&connector.name), tool)?, args) }),
        (Op::Call { connector, tool, args }, [run, rest @ ..]) => {
            let tool = tool_of(&server_name(&connector.name), tool)?;
            let out = stdout_of(run, "claude")?;
            let cost_usd = cost(&out);
            let content = parse_call(&out, &tool, args)?;
            // An answer too large for the agent to pass on is read back from where it saved it.
            match rest {
                [] => match adapter.spilled_result(&text_of(&content)) {
                    Some(_) => Ok(Step::ReadSpilled { text: text_of(&content) }),
                    None => done(Answer::Called { called: Called { content, structured: Value::Null, is_error: false, cost_usd } }),
                },
                [body] => {
                    let content = match body.as_str() {
                        Some(b) => json!([{ "type": "text", "text": b }]),
                        None => content,
                    };
                    done(Answer::Called { called: Called { content, structured: Value::Null, is_error: false, cost_usd } })
                }
                _ => Err("the call took more steps than it has".into()),
            }
        }
        _ => Err("the exchange took more steps than it has".into()),
    }
}

/// Refuse while the compartment's Claude folder defines MCP servers or turns on plugins:
/// they would start outside any sandbox (a run that keeps the claude.ai connectors cannot use
/// `--strict-mcp-config`, which drops them too).
pub fn guard(name: &str, path: &str, home: &str, text: &str) -> Option<String> {
    match name {
        ".claude.json" => {
            let v: Value = match serde_json::from_str(text) {
                Ok(v) => v,
                Err(e) => return Some(format!("{path}: {e}")),
            };
            let has = |m: &Value| m["mcpServers"].as_object().is_some_and(|o| !o.is_empty());
            let in_projects = v["projects"].as_object().is_some_and(|p| p.values().any(has));
            (has(&v) || in_projects).then(|| {
                format!(
                    "{path} lists MCP servers (claude mcp add) that Claude Code would start outside cpt's rules: a person removes them \
                     (CLAUDE_CONFIG_DIR={home} claude mcp remove <name>) or turns them into cpt connectors (cpt connectors prints entries)"
                )
            })
        }
        "settings.json" => {
            let v: Value = match serde_json::from_str(text) {
                Ok(v) => v,
                Err(e) => return Some(format!("{path}: {e}")),
            };
            v["enabledPlugins"].as_object().is_some_and(|p| p.values().any(|x| x != false)).then(|| {
                format!("{path} turns on Claude Code plugins, which can bring MCP servers Claude Code would start outside cpt's rules: a person turns them off there")
            })
        }
        _ => None,
    }
}
