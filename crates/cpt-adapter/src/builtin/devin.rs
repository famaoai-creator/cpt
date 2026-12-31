//! Devin CLI, on this machine only: its own `HOME` and XDG folders per compartment (its
//! sign-in, settings and sessions), cpt's user `config.json` (hooks, permission rules,
//! sandbox network) and `mcp_config.json`, started `--sandbox` in the autonomous mode,
//! in-process (no daemon shared between launches).
//!
//! Devin's sandbox reads everything but what a rule hides, and a rule cannot reopen a
//! folder inside a hidden one: it gets [`Rules::hidden`], item by item. The folders an
//! agreement opens stay hidden; shared data is read through the cpt tool `read`, which
//! records it. Devin's hooks see no `cwd`, and refuse with exit code 2.

use crate::{
    glob_reach, mcp_server_of, path_in, strings, tokens, Access, Adapter, Describe, HookOut, Launch, McpLoading, Reach, Refusals, Rules, Usage, UsageSource,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug)]
pub struct Devin;

const RESERVED: &[&str] = &[
    "hooks",
    "permissions",
    "sandbox",
    "mcpServers",
    "read_config_from",
    "permission_mode",
    "subagents_enabled",
    "local_tools_bypass_permissions",
    "proxy",
    "auto_update",
];

/// Commands (in the sandbox), plans, questions, skills, and listing MCP servers.
/// The shell: its sandbox holds it (see Reach::Shell).
const SHELL: &[&str] = &["exec", "get_output", "write_to_process", "kill_shell"];

const INSIDE: &[&str] = &["todo_write", "exit_plan_mode", "ask_user_question", "skill", "mcp_list_servers", "mcp_list_tools"];

/// Where Devin's file tools put the path.
/// Devin keeps its conversations in SQLite: each model answer with its metrics (input not
/// read from the cache, output, cache reads and writes), its model and its time.
const USAGE_QUERY: &str = "select json_object('conversation', session_id, 'id', json_extract(chat_message, '$.message_id'), \
     'time', created_at, 'model', json_extract(chat_message, '$.metadata.generation_model'), \
     'metrics', json(json_extract(chat_message, '$.metadata.metrics'))) from message_nodes \
     where json_valid(chat_message) and json_extract(chat_message, '$.metadata.metrics.input_tokens') is not null";

const PATH_KEYS: &[&str] = &["file_path", "path", "notebook_path", "absolute_path", "target_file"];

impl Adapter for Devin {
    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: false,
            name: "devin".into(),
            display: "Devin".into(),
            home_suffix: ".devin".into(),
            program: "devin".into(),
            program_var: "CPT_DEVIN".into(),
            reserved_settings: strings(RESERVED),
            refusals: Refusals {
                subcommands: strings(&["cloud", "ssh", "forward", "desktop", "daemon", "uninstall", "update", "setup"]),
                flags: strings(&["--cloud", "--config", "--permission-mode", "--process-model", "--respect-workspace-trust", "--sandbox", "--model"]),
                // Its ACP server, for cpt ask (whose client serves no files and no terminal).
                ask_only: strings(&["acp"]),
                // Devin reads these from the working directory up; their permissions, hooks
                // and MCP servers would sit above cpt's.
                project_files: strings(&[
                    ".devin/config.json",
                    ".devin/config.local.json",
                    ".devin/hooks.v1.json",
                    ".devin/mcp_config.json",
                    ".devin/mcp_config.local.json",
                ]),
                why: "cpt sets it from the compartment's rules, or it would run outside them (cloud sessions, a client \
                      that serves files, another config file, other permission modes, or project settings above \
                      cpt's); choose a model with cpt run --model"
                    .into(),
            },
            // Devin's hooks see no `cwd`.
            cwd_env: Some("DEVIN_PROJECT_DIR".into()),
            // Devin's models carry their effort in their names.
            efforts: Vec::new(),
            protected: crate::strings(&["config/devin/"]),
            skills: Vec::new(),
            shell_mediated: false,
            probe: strings(&["--version"]),
            own_env: strings(&["DEVIN_", "WINDSURF_", "CODEIUM_"]),
            headless: strings(&["-p", "{prompt}"]),
            credentials: Vec::new(),
            sign_in: true,
            account_commands: strings(&["auth"]),
            usage: vec![UsageSource { glob: "data/devin/cli/sessions.db".into(), sqlite: Some(USAGE_QUERY.into()) }],
            // Its own and, when imports are on, other tools' (cpt turns the imports off).
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            instructions: strings(&["AGENTS.md", "AGENT.md", "CLAUDE.md", ".windsurfrules", ".cursor/rules"]),
            model_limits: Vec::new(),
            // cpt's servers are in the mcp_config.json cpt writes; nothing else is loaded.
            mcp: Some(McpLoading::default()),
            memory: Vec::new(),
            home_private: strings(&[".config/devin/", ".local/share/devin/"]),
            endpoint_setting: None,
        }
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        let mut notes = Vec::new();
        if r.claude_ai {
            notes.push("claude.ai:  not used by Devin".to_owned());
        }
        notes.push(format!("web:        {}", if r.web { "Devin webfetch" } else { "closed" }));
        notes.push("tools:      shell (sandboxed), file tools, cpt, allowed connectors; subagents off; any other tool is refused".to_owned());
        notes.push("cloud:      local agent only (in-process); Devin cloud imports off".to_owned());
        // Devin starts its hooks with its own environment, which cpt sets.
        let config = config(&r.hook_command, r);
        let mcp = json!({ "mcpServers": r.servers });
        let pretty = |v: &Value| crate::pretty(v);
        let dir = format!("{}/config/devin", r.agent_home);
        let files = vec![(format!("{dir}/config.json"), pretty(&config)), (format!("{dir}/mcp_config.json"), pretty(&mcp))];
        // Its own home too: Devin also reads hooks and servers from `~/.claude*` and skills
        // from other agents' folders in the home directory.
        let mut env = vec![("HOME".to_owned(), r.agent_home.clone())];
        // Also as variables: `devin acp` (cpt ask) and the agent child of `devin -p` read
        // them, not the flags of the command that started them.
        env.extend([("DEVIN_SANDBOX".to_owned(), "true".to_owned()), ("DEVIN_PERMISSION_MODE".to_owned(), "autonomous".to_owned())]);
        if let Some(m) = &r.model {
            env.push(("DEVIN_MODEL".to_owned(), m.clone()));
        }
        for (k, sub) in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache")] {
            env.push((k.to_owned(), format!("{}/{sub}", r.agent_home)));
        }
        // cpt decides what the folder may do (project settings that could widen it stop the
        // launch: see `refusals`), so Devin's own trust question is not asked.
        let mut args =
            ["--sandbox", "--permission-mode", "autonomous", "--process-model", "in-process", "--respect-workspace-trust", "false"].map(str::to_owned).to_vec();
        if let Some(m) = &r.model {
            args.extend(["--model".to_owned(), m.clone()]);
        }
        if r.effort.is_some() {
            return Err("Devin takes no effort; its models name it (devin models)".into());
        }
        Ok(Launch { files, env, args, notes, settings: config, mcp })
    }

    fn classify(&self, tool: &str, ti: &Value, cwd: &Path) -> Result<Reach, String> {
        let path = || path_in(ti, PATH_KEYS);
        Ok(match tool {
            "read" | "notebook_read" => Reach::Files(vec![(Access::Read, path().ok_or_else(|| format!("{tool} without a path"))?)]),
            "write" | "edit" | "notebook_edit" => Reach::Files(vec![(Access::Write, path().ok_or_else(|| format!("{tool} without a path"))?)]),
            "apply_patch" => super::codex::Codex.classify(tool, ti, cwd)?,
            "grep" => Reach::Files(vec![(Access::Read, path().unwrap_or_else(|| cwd.to_path_buf()))]),
            "glob" => glob_reach(path().unwrap_or_else(|| cwd.to_path_buf()), ti["pattern"].as_str()),
            "webfetch" => Reach::Connection(crate::WEB.into()),
            "mcp_call_tool" | "mcp_read_resource" => match ti["server"].as_str().or_else(|| ti["server_name"].as_str()) {
                Some("cpt") => Reach::Inside,
                other => Reach::McpServer(other.map(str::to_owned)),
            },
            t if t.starts_with("mcp__") => match mcp_server_of(t).unwrap_or_default() {
                "cpt" => Reach::Inside,
                s => Reach::Connection(s.into()),
            },
            // Asking for a wider scope would widen its sandbox.
            "request_scope" => Reach::Refuse("the compartment keeps the scope cpt run set; a wider one is not granted".into()),
            t if SHELL.contains(&t) => Reach::Shell,
            t if INSIDE.contains(&t) => Reach::Inside,
            _ => Reach::Unknown,
        })
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        match deny {
            // Devin blocks on exit code 2, with the reason on stderr and in the JSON.
            Some(reason) => HookOut { stdout: Some(json!({ "decision": "block", "reason": reason }).to_string()), stderr: Some(reason.to_owned()), exit: 2 },
            None => HookOut::default(),
        }
    }

    /// Its ACP server (cpt ask resumes with `session/load`); cpt's own flags before it keep
    /// it in this process.
    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, crate::AskProtocol)> {
        Some((strings(&["acp"]), crate::AskProtocol::Acp))
    }

    fn usage(&self, _source: usize, _file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        Ok(records
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .map(|v| {
                let m = &v["metrics"];
                Usage {
                    conversation: v["conversation"].as_str().map(str::to_owned),
                    id: v["id"].as_str().map(str::to_owned),
                    time: v["time"].as_i64(),
                    model: v["model"].as_str().map(str::to_owned),
                    input: tokens(&m["input_tokens"]),
                    output: tokens(&m["output_tokens"]),
                    cache_read: tokens(&m["cache_read_tokens"]),
                    cache_write: tokens(&m["cache_creation_tokens"]),
                    cache_write_1h: 0,
                    ..Usage::default()
                }
            })
            .collect())
    }
}

/// Devin's user `config.json` for a session: the cpt hook on every tool, the sandbox's
/// rules (hidden places, writes in the compartment only, not into its fixed areas nor
/// Devin's project settings), the network only for the label's hosts, nothing imported
/// from other tools or from Devin's cloud, and no subagents (cpt does not see whether
/// hooks reach them).
fn config(hook: &str, r: &Rules) -> Value {
    let handler = |timeout: u64| json!([{ "type": "command", "command": hook, "timeout": timeout }]);
    let mut deny: Vec<String> = r.hidden.iter().flat_map(|p| [format!("Read({p})"), format!("Read({p}/**)")]).collect();
    deny.extend(r.read_only.iter().flat_map(|p| [format!("Write({p})"), format!("Write({p}/**)")]));
    deny.extend([format!("Write({}/**/.devin/**)", r.dir), format!("Write({}/.devin/**)", r.dir)]);
    let mut allow = vec![format!("Write({}/**)", r.dir), "mcp__cpt__*".to_owned()];
    allow.extend(r.servers.keys().filter(|k| k.as_str() != "cpt").map(|k| format!("mcp__{k}__*")));
    let imports = ["agents_standard", "cursor", "windsurf", "claude", "copilot", "codex", "kiro", "opencode", "zed", "cloud"];
    let mut config = json!({
        "hooks": {
            "SessionStart": [{ "matcher": "", "hooks": handler(30) }],
            "SessionEnd": [{ "matcher": "", "hooks": handler(10) }],
            "PreToolUse": [{ "matcher": "", "hooks": handler(30) }],
            "PostToolUse": [{ "matcher": "^exec$", "hooks": handler(30) }],
        },
        "permissions": { "deny": deny, "allow": allow, "ask": [] },
        "read_config_from": imports.iter().map(|k| (k.to_string(), json!(false))).collect::<serde_json::Map<_, _>>(),
        "sandbox": {
            // An allow list with no real domain in it closes the network.
            "allowed_domains": if r.hosts.is_empty() { vec!["cpt.invalid".to_owned()] } else { r.hosts.clone() },
            "network_mode": "full",
        },
        "subagents_enabled": false,
        "auto_update": false,
        "local_tools_bypass_permissions": false,
    });
    if let Value::Object(m) = &mut config {
        m.extend(r.llm_settings.clone());
    }
    config
}
