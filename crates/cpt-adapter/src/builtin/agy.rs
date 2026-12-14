//! Antigravity CLI (`agy`), on this machine: its own `HOME` per compartment (its sign-in,
//! settings, conversations and MCP servers live under `~/.gemini`), cpt's hooks in
//! `~/.gemini/config/hooks.json`, the cpt MCP server and the label's connectors in
//! `~/.gemini/config/mcp_config.json`, permission rules in its `settings.json`.
//!
//! Antigravity's sandbox holds only its shell, which the model may ask to leave
//! (`BypassSandbox`), and cpt cannot say there what to hide nor which hosts to reach. So
//! the shell is refused: Antigravity works with its file tools, which the hook checks one
//! call at a time, the cpt tools, and the connectors the label allows. Subagents (its
//! browser among them) are refused too: cpt does not see whether its hooks reach them.
//!
//! Its hooks get the call as `toolCall {name, args}` (cpt reads them as Claude Code's),
//! refuse with `{"decision": "deny"}`, and at `Stop` go on with `{"decision": "continue"}`.

use crate::{
    strings, tokens, unix_of_rfc3339, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading, MediaAuthFile, MediaFile, MediaJob, Reach, Refusals,
    Rules, Usage, UsageSource,
};
use serde_json::{json, Value};
use std::path::{Component, Path};

#[derive(Debug)]
pub struct Agy;

/// Keys of `settings.json` cpt writes.
const RESERVED: &[&str] = &[
    "hooks",
    "mcpServers",
    "permissions",
    "trustedWorkspaces",
    "allowNonWorkspaceAccess",
    "model",
    "modelProvider",
    "statusLine",
    "includeDefaultCustomizations",
];

const SHELL: &[&str] = &["run_command", "manage_task", "send_command_input", "command_status", "read_terminal"];
const SUBAGENTS: &[&str] = &["invoke_subagent", "manage_subagents", "browser_subagent"];
/// Plans, questions, task lists, and what the agent says to the person.
const INSIDE: &[&str] = &["task_boundary", "notify_user", "ask_user", "ask_user_question", "todo_write", "update_plan", "list_resources"];

const UNIFIED_AUTH: &[MediaAuthFile] = &[
    MediaAuthFile {
        source: ".gemini/antigravity-cli/antigravity-oauth-token-unified-session",
        target: ".gemini/antigravity-cli/antigravity-oauth-token-unified-session",
        optional: false,
    },
    MediaAuthFile {
        source: ".gemini/antigravity-cli/antigravity-oauth-token-unified",
        target: ".gemini/antigravity-cli/antigravity-oauth-token-unified",
        optional: false,
    },
];
const STANDARD_AUTH: &[MediaAuthFile] =
    &[MediaAuthFile { source: ".gemini/antigravity-cli/antigravity-oauth-token", target: ".gemini/antigravity-cli/antigravity-oauth-token", optional: false }];

fn gemini(r: &Rules) -> String {
    format!("{}/.gemini", r.agent_home)
}

impl Adapter for Agy {
    fn media_job(&self, output: &str) -> Option<MediaJob> {
        if output != "image" {
            return None;
        }
        let settings = json!({
            "permissions": { "allow": [], "ask": [], "deny": ["command(*)", "read_url(*)", "mcp(*)"] },
            "trustedWorkspaces": [],
            "allowNonWorkspaceAccess": false,
            "includeDefaultCustomizations": false,
        });
        let mcp = json!({ "mcpServers": {} });
        let hooks_doc = json!({ "cpt": {
            "enabled": true,
            "PreToolUse": [{ "matcher": ".*", "hooks": [{ "type": "command", "timeout": 30, "command":
                "{hook} || printf '%s\\n' '{\"decision\":\"deny\",\"reason\":\"the media check could not run\"}'"
            }] }],
        }});
        Some(MediaJob {
            accepts_reference: true,
            reference_args: &[],
            home_var: "HOME",
            env: &[("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "true")],
            auth_sets: &[UNIFIED_AUTH, STANDARD_AUTH],
            files: vec![
                MediaFile { path: ".gemini/antigravity-cli/settings.json".into(), content: crate::pretty(&settings) },
                MediaFile { path: ".gemini/config/mcp_config.json".into(), content: crate::pretty(&mcp) },
                MediaFile { path: ".gemini/config/hooks.json".into(), content: crate::pretty(&hooks_doc) },
            ],
            output_dirs: &[".gemini/antigravity-cli/brain"],
            tool: "image-generator",
            args: &[
                "--dangerously-skip-permissions",
                "--disable-slash-commands",
                "--output-format",
                "json",
                "--print",
                "Read prompt.txt in the current directory and use only the image-generator subagent (generate_image) to generate one image matching it. If reference.png exists in the current directory, use it as the reference image. Save the result as result.png in the current directory if the tool allows it.",
            ],
        })
    }

    fn check_media_tool(&self, payload: &Value) -> Option<String> {
        let Some(tool) = payload["toolCall"]["name"].as_str().or_else(|| payload["tool_name"].as_str()) else {
            return Some("missing tool name in media hook payload".into());
        };
        let args = payload.get("toolCall").and_then(|c| c.get("args")).or_else(|| payload.get("tool_input")).unwrap_or(&Value::Null);
        match tool {
            "generate_image" => None,
            "invoke_subagent" if args["TypeName"].as_str() == Some("image-generator") => None,
            "read_file" | "view_file" => {
                let Some(path) = crate::path_in(args, &["Path", "AbsolutePath", "File", "TargetFile"]) else {
                    return Some(format!("{tool} without a path"));
                };
                if path.components().any(|c| matches!(c, Component::ParentDir)) {
                    return Some("media job may read only prompt.txt or reference.png in its work folder".into());
                }
                let mut cs = path.components().filter(|c| !matches!(c, Component::CurDir));
                let rel_ok = matches!((cs.next(), cs.next()), (Some(Component::Normal(n)), None) if n == "prompt.txt" || n == "reference.png");
                let cwd_ok = payload["cwd"].as_str().filter(|c| !c.is_empty()).is_some_and(|c| {
                    let base = Path::new(c);
                    path == base.join("prompt.txt") || path == base.join("reference.png")
                });
                if rel_ok || cwd_ok {
                    None
                } else {
                    Some("media job may read only prompt.txt or reference.png in its work folder".into())
                }
            }
            _ => Some(format!("tool '{tool}' is not allowed in an isolated media job")),
        }
    }

    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: false,
            name: "agy".into(),
            display: "Antigravity CLI".into(),
            home_suffix: ".agy".into(),
            program: "agy".into(),
            program_var: "CPT_AGY".into(),
            reserved_settings: strings(RESERVED),
            refusals: Refusals {
                subcommands: strings(&["install", "mcp", "plugin", "plugins", "remote-control", "mic-serve", "update"]),
                flags: strings(&[
                    "--add-dir",
                    "--agent",
                    "--dangerously-skip-permissions",
                    "--mode",
                    "--model",
                    "--effort",
                    "--new-project",
                    "--project",
                    "--remote-agent",
                    "--remote-control",
                    "--sandbox",
                    "--settings",
                    "--gemini_dir",
                    "--gemini-dir",
                    "--app_data_dir",
                    "--app-data-dir",
                    "--cli_dir_name",
                    "--cloud_code_endpoint",
                    "--ide-mcp-port",
                    "--ide_mcp_port",
                    "--include-default-customizations",
                ]),
                // Its ACP server, for cpt ask.
                ask_only: strings(&["acp"]),
                // Antigravity reads these from the folders up to the repository root: hooks,
                // plugins (with MCP servers), skills, rules and agents beside cpt's.
                project_files: strings(&[".agents", ".agent", "_agents", "_agent"]),
                why: "cpt sets it from the compartment's rules, or it would run outside them (other folders, settings, \
                      permission modes, remote agents or remote control); choose a model with cpt run --model and an \
                      effort with --effort"
                    .into(),
            },
            cwd_env: None,
            efforts: strings(&["low", "medium", "high", "xhigh", "max"]),
            // Each conversation's full transcript: one line per model call with its tokens.
            protected: crate::strings(&[".gemini/settings.json", ".gemini/config/", ".gemini/antigravity-cli/settings.json"]),
            skills: Vec::new(),
            shell_mediated: true,
            probe: strings(&["--help"]),
            own_env: Vec::new(),
            headless: Vec::new(),
            credentials: Vec::new(),
            sign_in: true,
            usage: vec![UsageSource { glob: ".gemini/antigravity-cli/brain/*/.system_generated/logs/transcript_full.jsonl".into(), sqlite: None }],
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            instructions: strings(&["GEMINI.md", "AGENTS.md"]),
            model_limits: Vec::new(),
            // cpt's servers are in the mcp_config.json cpt writes; nothing else is loaded.
            mcp: Some(McpLoading::default()),
            memory: Vec::new(),
            home_private: Vec::new(),
            endpoint_setting: None,
        }
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        let mut notes = Vec::new();
        if r.claude_ai {
            notes.push("claude.ai:  not used by Antigravity".to_owned());
        }
        notes.push(format!("web:        {}", if r.web { "Antigravity web search and URL reading" } else { "closed" }));
        notes.push("tools:      file tools, cpt, allowed connectors; the shell and subagents are refused".to_owned());
        if let Some((k, _)) = r.hook_env.iter().find(|(_, v)| v.contains('\'')) {
            return Err(format!("{k} contains a single quote"));
        }
        let prefix: String = r.hook_env.iter().map(|(k, v)| format!("{k}='{v}' ")).collect();
        let hook = format!("{prefix}{}", r.hook_command);
        let pretty = |v: &Value| crate::pretty(v);
        let settings = settings(r);
        let mcp = json!({ "mcpServers": r.servers });
        let g = gemini(r);
        let files = vec![
            (format!("{g}/antigravity-cli/settings.json"), pretty(&settings)),
            (format!("{g}/config/hooks.json"), pretty(&hooks(&hook))),
            (format!("{g}/config/mcp_config.json"), pretty(&mcp)),
        ];
        let env = vec![("HOME".to_owned(), r.agent_home.clone()), ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_owned(), "true".to_owned())];
        let mut args = vec!["--dangerously-skip-permissions".to_owned()];
        if let Some(e) = &r.effort {
            args.extend(["--effort".to_owned(), e.clone()]);
        }
        Ok(Launch { files, env, args, notes, settings, mcp })
    }

    fn classify(&self, tool: &str, a: &Value, cwd: &Path) -> Result<Reach, String> {
        let path = |keys: &[&str]| crate::path_in(a, keys);
        let need = |keys: &[&str]| path(keys).ok_or_else(|| format!("{tool} without a path"));
        Ok(match tool {
            t if SHELL.contains(&t) => Reach::Refuse(
                "the compartment does not run Antigravity's shell: its sandbox can be left and cpt cannot set what it hides; use the file tools and the cpt tools".into(),
            ),
            t if SUBAGENTS.contains(&t) => Reach::Refuse("subagents are off: cpt does not see whether its hooks reach them".into()),
            "read_file" | "view_file" | "view_file_outline" | "view_code_item" => {
                Reach::Files(vec![(Access::Read, need(&["Path", "AbsolutePath", "File", "TargetFile"])?)])
            }
            "write_file" | "write_to_file" | "edit_file" | "replace_file_content" | "multi_replace_file_content" => {
                Reach::Files(vec![(Access::Write, need(&["Path", "TargetFile", "AbsolutePath", "File"])?)])
            }
            "grep_search" => Reach::Files(vec![(Access::Read, path(&["SearchPath", "SearchDirectory", "Path"]).unwrap_or_else(|| cwd.to_path_buf()))]),
            "find_by_name" => crate::glob_reach(path(&["SearchDirectory", "Path"]).unwrap_or_else(|| cwd.to_path_buf()), a["Pattern"].as_str()),
            "list_dir" => Reach::Files(vec![(Access::Read, path(&["DirectoryPath", "Path"]).unwrap_or_else(|| cwd.to_path_buf()))]),
            "read_url_content" | "search_web" | "read_url" => Reach::Connection(crate::WEB.into()),
            "generate_image" => Reach::Refuse("image generation sends the session's data to a service outside the compartment's connections; use cpt generate".into()),
            "mcp_tool" | "call_mcp_tool" | "read_mcp_resource" | "list_mcp_resources" => match a["ServerName"].as_str().or_else(|| a["serverName"].as_str()) {
                Some("cpt") => Reach::Inside,
                other => Reach::McpServer(other.map(str::to_owned)),
            },
            t if INSIDE.contains(&t) => Reach::Inside,
            t => match t.strip_prefix("mcp__").or_else(|| t.strip_prefix("mcp_")).and_then(|s| s.split_once(['_', '/']).map(|(s, _)| s)) {
                Some("cpt") => Reach::Inside,
                Some(s) if !s.is_empty() => Reach::Connection(s.into()),
                _ => Reach::Unknown,
            },
        })
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        match deny {
            Some(reason) => HookOut { stdout: Some(json!({ "decision": "deny", "reason": reason }).to_string()), stderr: Some(reason.to_owned()), exit: 0 },
            None => HookOut::default(),
        }
    }

    /// A payload in its terms (`hookEventName`, `conversationId`, `toolCall {name, args}`)
    /// read as Claude Code's; what Claude Code's terms already name is kept.
    fn translate_hook(&self, v: &mut Value) {
        let Value::Object(m) = v else { return };
        let copy = |m: &mut serde_json::Map<String, Value>, from: Value, to: &str| {
            if !m.contains_key(to) && !from.is_null() {
                m.insert(to.to_owned(), from);
            }
        };
        let (event, conv, call) = (m.get("hookEventName").cloned(), m.get("conversationId").cloned(), m.get("toolCall").cloned());
        copy(m, event.unwrap_or(Value::Null), "hook_event_name");
        copy(m, conv.unwrap_or(Value::Null), "session_id");
        if let Some(c) = call {
            copy(m, c["name"].clone(), "tool_name");
            copy(m, c["args"].clone(), "tool_input");
        }
    }

    /// At `Stop` it goes on with `continue` where Claude Code takes `block`; the rest of
    /// cpt's answers it reads as Claude Code does.
    fn translate_answer(&self, event: &str, out: &mut HookOut) {
        if event != "Stop" {
            return;
        }
        let Some(mut said) = out.stdout.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()) else { return };
        if said["decision"] == "block" {
            said["decision"] = json!("continue");
            out.stdout = Some(said.to_string());
        }
    }

    /// A transcript line of a model call: `input_tokens` (not read from the cache),
    /// `cache_read_tokens`, `output_tokens` (thinking included), `model`, `created_at`. The
    /// conversation is the folder under `brain/`.
    fn usage(&self, _source: usize, file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        let conv = file.split('/').skip_while(|p| *p != "brain").nth(1).map(str::to_owned);
        Ok(records
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v.get("input_tokens").is_some() || v.get("output_tokens").is_some())
            .map(|v| Usage {
                id: Some(format!("{}:{}", conv.as_deref().unwrap_or_default(), v["step_index"])),
                conversation: conv.clone(),
                time: v["created_at"].as_str().and_then(unix_of_rfc3339),
                model: v["model"].as_str().map(str::to_owned),
                input: tokens(&v["input_tokens"]),
                output: tokens(&v["output_tokens"]),
                cache_read: tokens(&v["cache_read_tokens"]),
                ..Usage::default()
            })
            .collect())
    }

    /// Its ACP server (`agy acp`); cpt ask resumes with `session/load`.
    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Some((strings(&["acp"]), AskProtocol::Acp))
    }
}

/// `settings.json`: deny rules for what the compartment closes (its file tools also go
/// through the hook), the model the person chose, and no default customizations of
/// Antigravity's that would bring in rules or skills from elsewhere.
fn settings(r: &Rules) -> Value {
    let mut deny: Vec<String> = r.hidden.iter().map(|p| format!("read_file({p})")).collect();
    deny.extend(r.hidden.iter().chain(&r.read_only).map(|p| format!("write_file({p})")));
    for f in [".agents", ".agent", "_agents", "_agent"] {
        deny.push(format!("write_file({}/{f})", r.dir));
    }
    let mut s = json!({
        "permissions": { "allow": [], "ask": [], "deny": deny },
        "trustedWorkspaces": [],
        "allowNonWorkspaceAccess": true,
        "includeDefaultCustomizations": false,
    });
    if let Some(m) = &r.model {
        s["model"] = json!(m);
    }
    if let Value::Object(o) = &mut s {
        o.extend(r.llm_settings.clone());
    }
    s
}

/// `hooks.json`: cpt's hook on the session's start, every tool, and the stop.
fn hooks(hook: &str) -> Value {
    let h = json!([{ "type": "command", "command": hook, "timeout": 30 }]);
    json!({ "cpt": {
        "enabled": true,
        "SessionStart": h,
        // Antigravity runs a tool whose hook fails: a hook that cannot run says no instead.
        "PreToolUse": [{ "matcher": ".*", "hooks": [{ "type": "command", "timeout": 30, "command": format!(
            "{hook} || printf '%s\\n' '{{\"decision\":\"deny\",\"reason\":\"the compartment check could not run\"}}'"
        ) }] }],
        "Stop": h,
    }})
}
