//! Cursor Agent (`cursor-agent`), on this machine: its own `HOME` per compartment (so its
//! `~/.cursor` is the compartment's: `hooks.json`, `mcp.json`, and `cli-config.json` under
//! `CURSOR_CONFIG_DIR`), cpt's hooks, the cpt MCP server and the label's connectors. Nothing
//! is read from the person's own Cursor settings, and the project files that could add
//! hooks or servers stop the launch (see `refusals`).
//!
//! The shell is refused: Cursor's sandbox is its own, and cpt cannot hold it to the
//! compartment's rules (as with Grok). The file tools are checked one call at a time by the
//! hook, the cpt tools run through cpt's MCP server, and the connectors the label allows.
//!
//! Its hooks answer in JSON on stdout, each event in its own fields (see `translate_answer`):
//! `{"permission": "deny"}` refuses a tool call. A hook that cannot run is a failure Cursor
//! stops on (`failClosed`).
//!
//! `worker` is refused whole. Without `--pool` it is a personal My Machines worker (any
//! plan). With `--pool` it joins an Enterprise self-hosted pool, and `worker controller`
//! claims or warms that pool. A `cursor-agent` whose `--version` line is Grok's (`grok …`
//! or `[unified]`) is the switched CLI: cpt does not start it as Cursor Agent.

use crate::{mcp_server_of, path_in, strings, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading, Reach, Refusals, Rules};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug)]
pub struct Cursor;

/// Keys cpt writes itself (in `cli-config.json` or the hooks and servers files): a contract may
/// not set them.
const RESERVED: &[&str] = &["version", "hooks", "permissions", "sandbox", "mcpServers", "approvalMode"];

/// Paths the file tools name, in the order Cursor's tools use them.
const PATH_KEYS: &[&str] = &["file_path", "target_file", "path", "target_directory"];

/// Plans, questions, and mode switches: nothing outside the session.
const INSIDE: &[&str] = &["TodoWrite", "AskQuestion", "SwitchMode"];

/// The events cpt's hooks answer: a session's start and end, and every tool call (its MCP
/// calls too, which name their server only at `beforeMCPExecution`).
const EVENTS: &[(&str, u64)] = &[("sessionStart", 30), ("sessionEnd", 10), ("preToolUse", 30), ("beforeMCPExecution", 30), ("stop", 30)];

fn home(r: &Rules) -> String {
    format!("{}/.cursor", r.agent_home)
}

impl Adapter for Cursor {
    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: false,
            name: "cursor".into(),
            display: "Cursor Agent".into(),
            home_suffix: ".cursor".into(),
            program: "cursor-agent".into(),
            program_var: "CPT_CURSOR".into(),
            reserved_settings: strings(RESERVED),
            refusals: Refusals {
                subcommands: strings(&[
                    "bedrock",
                    "generate-rule",
                    "install-shell-integration",
                    "mcp",
                    "persist",
                    "plugin",
                    "rule",
                    "team",
                    "uninstall-shell-integration",
                    "update",
                    "worker",
                ]),
                flags: strings(&[
                    "--api-key",
                    "--approve-mcps",
                    "--add-dir",
                    "--auto-review",
                    "--endpoint",
                    "-e",
                    "--force",
                    "-f",
                    "--header",
                    "-H",
                    "--model",
                    "--plugin-dir",
                    "--sandbox",
                    "--skip-worktree-setup",
                    "--trust",
                    "--workspace",
                    "--worktree",
                    "--worktree-base",
                    "--yolo",
                ]),
                // Its ACP server (`cursor-agent acp`), for cpt ask.
                ask_only: strings(&["acp"]),
                // Cursor reads these from the working directory up; their hooks, servers and
                // permissions would sit beside or above cpt's (it loads Claude Code's hooks
                // too, from both of its project settings files).
                project_files: strings(&[
                    ".cursor/hooks.json",
                    ".cursor/cli-config.json",
                    ".cursor/cli.json",
                    ".cursor/mcp.json",
                    ".claude/settings.json",
                    ".claude/settings.local.json",
                ]),
                why: "cpt sets it from the compartment's rules, or it would run outside them (other folders, approval modes, sandbox \
                      settings, workspace trust, a personal My Machines worker or an Enterprise pool, or project settings beside \
                      cpt's); choose a model with cpt run --model"
                    .into(),
            },
            cwd_env: None,
            // Cursor's models name their own effort.
            efforts: Vec::new(),
            protected: strings(&[".cursor/hooks.json", ".cursor/cli-config.json", ".cursor/cli.json", ".cursor/mcp.json"]),
            skills: Vec::new(),
            shell_mediated: true,
            probe: strings(&["--version"]),
            own_env: strings(&["CURSOR_"]),
            headless: Vec::new(),
            credentials: Vec::new(),
            sign_in: true,
            account_commands: strings(&["login", "logout", "status"]),
            usage: Vec::new(),
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            instructions: strings(&[".cursorrules", ".cursor/rules", "AGENTS.md", "CLAUDE.md", "CLAUDE.local.md"]),
            model_limits: Vec::new(),
            // cpt's servers are in the folder cpt writes; nothing else is loaded.
            mcp: Some(McpLoading::default()),
            memory: Vec::new(),
            home_private: Vec::new(),
            endpoint_setting: None,
        }
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        if r.effort.is_some() {
            return Err("Cursor Agent takes no effort; its models name it (cursor-agent --list-models)".into());
        }
        let mut notes = Vec::new();
        if r.claude_ai {
            notes.push("claude.ai:  not used by Cursor Agent".to_owned());
        }
        notes.push(format!("web:        {}", if r.web { "Cursor web fetch and search" } else { "closed" }));
        notes.push("tools:      file tools, cpt, allowed connectors; the shell is refused (Cursor's sandbox cannot hold it here); subagents off".to_owned());
        notes.push("sign-in:    once per compartment: cpt run --llm cursor -- login".to_owned());
        if let Some((k, _)) = r.hook_env.iter().find(|(_, v)| v.contains('\'')) {
            return Err(format!("{k} contains a single quote"));
        }
        let prefix: String = r.hook_env.iter().map(|(k, v)| format!("{k}='{v}' ")).collect();
        let hook = format!("{prefix}{}", r.hook_command);
        let mut cli: serde_json::Map<String, Value> = r.llm_settings.clone();
        cli.insert("version".into(), json!(1));
        cli.insert("permissions".into(), permissions(r));
        cli.insert("sandbox".into(), json!({ "mode": "disabled" }));
        let files = vec![
            (format!("{}/hooks.json", home(r)), crate::pretty(&hooks(&hook))),
            (format!("{}/mcp.json", home(r)), crate::pretty(&json!({ "mcpServers": r.servers }))),
            (format!("{}/cli-config.json", home(r)), crate::pretty(&Value::Object(cli.clone()))),
        ];
        let mut env = vec![("HOME".to_owned(), r.agent_home.clone()), ("CURSOR_CONFIG_DIR".to_owned(), home(r))];
        for (k, sub) in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache")] {
            env.push((k.to_owned(), format!("{}/{sub}", r.agent_home)));
        }
        // cpt's hooks decide every call, so Cursor asks nothing: no approval prompts, no
        // workspace-trust question, no MCP approval (the servers are cpt's and the label's).
        let mut args = vec!["--force".to_owned(), "--trust".to_owned(), "--approve-mcps".to_owned()];
        if let Some(m) = &r.model {
            args.extend(["--model".to_owned(), m.clone()]);
        }
        let settings = Value::Object(cli);
        Ok(Launch { files, env, args, notes, settings, mcp: json!({ "mcpServers": r.servers }) })
    }

    fn classify(&self, tool: &str, ti: &Value, cwd: &Path) -> Result<Reach, String> {
        let path = |keys: &[&str]| path_in(ti, keys);
        Ok(match tool {
            "Shell" => Reach::Refuse(
                "the compartment does not run Cursor's shell: its sandbox cannot hold shell commands here; use the file tools and the cpt tools".into(),
            ),
            "Read" => Reach::Files(vec![(Access::Read, path(PATH_KEYS).ok_or("Read without a path")?)]),
            "Write" | "Edit" | "StrReplace" | "Delete" => Reach::Files(vec![(Access::Write, path(PATH_KEYS).ok_or_else(|| format!("{tool} without a path"))?)]),
            "Grep" | "List" => Reach::Files(vec![(Access::Read, path(PATH_KEYS).unwrap_or_else(|| cwd.to_path_buf()))]),
            "Glob" => crate::glob_reach(
                path(&["target_directory", "path"]).unwrap_or_else(|| cwd.to_path_buf()),
                ti["glob_pattern"].as_str().or_else(|| ti["pattern"].as_str()),
            ),
            "WebFetch" | "WebSearch" => Reach::Connection(crate::WEB.into()),
            "Task" => Reach::Refuse("subagents are off: cpt does not see whether its hooks reach them".into()),
            t if INSIDE.contains(&t) => Reach::Inside,
            // Its MCP calls come first as `MCP:<tool>`, without their server; the decision
            // is made at `beforeMCPExecution`, which names the server.
            t if t.starts_with("MCP:") => Reach::Inside,
            t if t.starts_with("mcp__") => match mcp_server_of(t) {
                Some("cpt") => Reach::Inside,
                Some(s) if !s.is_empty() => Reach::Connection(s.into()),
                _ => Reach::McpServer(None),
            },
            _ => Reach::Unknown,
        })
    }

    fn translate_hook(&self, v: &mut Value) {
        let Value::Object(m) = v else { return };
        let event = match m.get("hook_event_name").and_then(Value::as_str) {
            Some("sessionStart") => Some("SessionStart"),
            Some("sessionEnd") => Some("SessionEnd"),
            Some("stop") => Some("Stop"),
            _ => None,
        };
        if let Some(e) = event {
            m.insert("hook_event_name".into(), json!(e));
        }
        // The payload has the directory as its workspace root when `cwd` is empty.
        if m.get("cwd").and_then(Value::as_str).is_none_or(str::is_empty) {
            let root = m.get("workspace_roots").and_then(|r| r.get(0)).and_then(Value::as_str).map(str::to_owned);
            if let Some(root) = root {
                m.insert("cwd".into(), json!(root));
            }
        }
        // A call of an MCP server comes as its tool's name alone; cpt names it by its server.
        let server = m.get("mcp_server_name").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        if let Some(server) = server {
            let name = m.get("tool_name").and_then(Value::as_str).filter(|t| !t.is_empty() && !t.starts_with("mcp__")).map(|t| format!("mcp__{server}__{t}"));
            if let Some(name) = name {
                m.insert("tool_name".into(), json!(name));
            }
        }
        // Its MCP tools' input comes as a JSON text.
        let parsed = m.get("tool_input").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok());
        if let Some(parsed) = parsed {
            m.insert("tool_input".into(), parsed);
        }
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        let body = match deny {
            Some(reason) => json!({ "permission": "deny", "user_message": reason, "agent_message": reason }),
            None => json!({ "permission": "allow" }),
        };
        HookOut { stdout: Some(body.to_string()), stderr: deny.map(|r| r.replace('\n', " ")), exit: 0 }
    }

    /// The answers to its other events, in their own fields (cursor.com/docs/agent/hooks):
    /// `sessionStart` takes `continue` and `user_message` but does not stop on them, so a
    /// stop also exits 2, which blocks; `stop` tells the session with `followup_message`;
    /// `sessionEnd` takes nothing. `preToolUse` and `beforeMCPExecution` keep `render`'s.
    fn translate_answer(&self, event: &str, out: &mut HookOut) {
        let said: Value = out.stdout.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        let body = match event {
            "SessionStart" if said["continue"] == false => {
                let why = said["stopReason"].as_str().unwrap_or("cpt stopped this session");
                out.exit = 2;
                json!({ "continue": false, "user_message": why })
            }
            "Stop" => match said["reason"].as_str() {
                Some(text) => json!({ "followup_message": text }),
                None => json!({}),
            },
            "SessionStart" | "SessionEnd" => json!({}),
            _ => return,
        };
        out.stdout = Some(body.to_string());
    }

    /// Its ACP server (`cursor-agent acp`); cpt ask resumes with `session/load`.
    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Some((strings(&["acp"]), AskProtocol::Acp))
    }

    /// Cursor's own CLI prints a build id (`2026.12.10-…`). The unified build, and a
    /// `cursor-agent` that was switched onto the Grok CLI, prints `grok …`.
    fn program_version(&self, line: &str) -> Result<(), String> {
        let grok = line.starts_with("grok ") || line.contains("[unified]");
        if grok {
            Err("this cursor-agent is the Grok CLI (a switched install, or the unified build). Its hooks and settings are \
                 Grok's, so cpt's Cursor Agent rules would not hold: run it with `cpt run --llm grok`. To use Cursor Agent, \
                 switch back with `cursor-agent update --channel cursor` and set CPT_CURSOR to that program"
                .into())
        } else {
            Ok(())
        }
    }

    fn explain_failure(&self, error: &str) -> Option<String> {
        (error.contains("Authentication required") || error.contains("Not logged in") || error.contains("agent login"))
            .then(|| "this compartment's Cursor Agent is not signed in: run `cpt run --llm cursor -- login` once".to_owned())
    }
}

/// `cli-config.json`'s permissions: the shell denied, and the places the compartment may not
/// read or write (the hook decides the rest; these are Cursor's own check as well).
fn permissions(r: &Rules) -> Value {
    let mut deny = vec!["Shell(*)".to_owned()];
    deny.extend(r.hidden.iter().flat_map(|p| [format!("Read({p})"), format!("Read({p}/**)"), format!("Write({p})"), format!("Write({p}/**)")]));
    deny.extend(r.read_only.iter().flat_map(|p| [format!("Write({p})"), format!("Write({p}/**)")]));
    for f in [".cursor/**", ".claude/**"] {
        deny.extend([format!("Write({}/{f})", r.dir), format!("Write({}/**/{f})", r.dir)]);
    }
    if !r.web {
        deny.extend(["WebFetch".to_owned(), "WebSearch".to_owned()]);
    }
    json!({ "allow": [], "deny": deny })
}

/// `hooks.json`: cpt's hook at the session's start and end, before every tool call, and before
/// each MCP call. A hook that fails to run stops the call (`failClosed`).
fn hooks(hook: &str) -> Value {
    let mut hooks = serde_json::Map::new();
    for (event, timeout) in EVENTS {
        hooks.insert((*event).to_owned(), json!([{ "command": hook, "timeout": timeout, "failClosed": true }]));
    }
    json!({ "version": 1, "hooks": hooks })
}
