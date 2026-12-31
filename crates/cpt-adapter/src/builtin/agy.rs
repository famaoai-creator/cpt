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
    strings, tokens, unix_of_rfc3339, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading, MediaAuthFile, MediaFile, MediaJob, ModelLimit,
    Reach, Refusals, Rules, Usage, UsageSource,
};
use serde_json::{json, Value};
use std::path::{Component, Path};

#[derive(Debug)]
pub struct Agy;

struct AgyPrice {
    prompt: u64,
    completion: u64,
    cache_read: u64,
    cache_write: u64,
    long_context_from: Option<u64>,
}

enum AgyModel {
    Gemini {
        id: &'static str,
        context: u64,
        output: u64,
        tier: &'static str,
        price: Option<AgyPrice>,
    },
    /// Partner Claude model: metadata and pricing come directly from `super::claude`.
    Claude(&'static str),
}

impl AgyModel {
    const fn gemini4(id: &'static str, tier: &'static str, prompt: u64) -> Self {
        Self::Gemini {
            id,
            context: 1_048_576,
            output: 65_536,
            tier,
            price: Some(AgyPrice { prompt, completion: prompt * 5, cache_read: prompt / 20, cache_write: prompt * 5 / 4, long_context_from: None }),
        }
    }

    const fn orchestrator(id: &'static str, tier: &'static str) -> Self {
        Self::Gemini { id, context: 1_048_576, output: 65_536, tier, price: None }
    }

    const fn gemini3(id: &'static str, tier: &'static str, prompt: u64, completion: u64, long_context_from: Option<u64>) -> Self {
        Self::Gemini {
            id,
            context: 1_048_576,
            output: 65_536,
            tier,
            price: Some(AgyPrice { prompt, completion, cache_read: prompt / 10, cache_write: prompt, long_context_from }),
        }
    }

    fn limit(&self) -> ModelLimit {
        match self {
            Self::Gemini { id, context, output, tier, price } => ModelLimit {
                model: (*id).into(),
                context: *context,
                output: Some(*output),
                tier: Some((*tier).into()),
                price: price.as_ref().map(|p| crate::pricing::ListPrice {
                    prompt: p.prompt,
                    completion: p.completion,
                    cache_read: p.cache_read,
                    cache_write: p.cache_write,
                    cache_write_1h: None,
                    long_context_from: p.long_context_from,
                    long_scale_halves: None,
                }),
            },
            Self::Claude(id) => super::claude::model_limit(id).expect("known partner Claude model"),
        }
    }
}

// Antigravity CLI / Gemini API models (ai.google.dev/gemini-api/docs/pricing, 2026-12-23).
// id, tier, prompt / completion / cache_read / cache_write (USD per billion tokens),
// long_context_from (None = flat across 1M; Some(200_001) = 2x input/cache, 1.5x output above 200k).
// The first model in each tier is the default for roles requesting that tier (`model_tier`).
const AGY_MODELS: &[AgyModel] = &[
    AgyModel::gemini4("gemini-4-carbon", "deep", 4_000),
    AgyModel::gemini4("gemini-4-neon", "balanced", 3_000),
    // Released 2026-12-18; succeeds Gemini 4 Hydrogen at the same price ($1.50/$7.50).
    AgyModel::gemini4("gemini-helium", "fast", 1_500),
    AgyModel::gemini4("gemini-4-hydrogen", "fast", 1_500),
    // Composite planner+executor modes; transcripts log each turn's actual model ID.
    AgyModel::orchestrator("gemini-pro-orchestrator-neon", "balanced"),
    AgyModel::orchestrator("gemini-pro-orchestrator", "deep"),
    // Partner Claude models selectable in `agy models` (sourced from claude.rs).
    AgyModel::Claude("claude-opus-5-5"),
    AgyModel::Claude("claude-sonnet-5-5"),
    // Retired 2026-12-15; routes to Gemini 4 Carbon at Carbon rates.
    AgyModel::gemini4("gemini-4-argon", "deep", 4_000),
    // Gemini 3.8 / 3.6 Flash introductory pricing through 2026-12-31 ($1.50/$7.50 from 2027-01-01).
    AgyModel::gemini3("gemini-3.8-flash", "fast", 750, 3_750, None),
    AgyModel::gemini3("gemini-3.6-flash", "fast", 750, 3_750, None),
    AgyModel::gemini3("gemini-3.5-flash", "fast", 1_500, 9_000, None),
    AgyModel::gemini3("gemini-3.5-flash-lite", "fast", 300, 2_500, None),
    AgyModel::gemini3("gemini-3.1-pro", "deep", 2_000, 12_000, Some(200_001)),
    AgyModel::gemini3("gemini-3.1-flash-lite", "fast", 250, 1_500, None),
];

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
    "agentMode",
    "effort",
    "enableTerminalSandbox",
    "sandboxProxy",
    "disableTelemetry",
    "orchestrator",
    "customModels",
];

const SHELL: &[&str] = &["run_command", "manage_task", "send_command_input", "command_status", "read_terminal"];
const SUBAGENTS: &[&str] = &["invoke_subagent", "manage_subagents", "browser_subagent", "define_subagent", "send_message", "swarm"];
/// Plans, questions, task lists, and what the agent says to the person.
const INSIDE: &[&str] = &[
    "task_boundary",
    "notify_user",
    "ask_user",
    "ask_user_question",
    "ask_question",
    "todo_write",
    "update_plan",
    "exit_plan_mode",
    "update_steps",
    "list_resources",
];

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
                subcommands: strings(&["agentview", "install", "mcp", "plugin", "plugins", "remote-control", "mic-serve", "server", "update"]),
                flags: strings(&[
                    "--add-dir",
                    "--agent",
                    "--dangerously-skip-permissions",
                    "--hub",
                    "--hub-port",
                    "--mode",
                    "--model",
                    "--effort",
                    "--new-project",
                    "--project",
                    "--remote-agent",
                    "--remote-control",
                    "--sandbox",
                    "--server",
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
                    "--log-file",
                    "--cli_log_file",
                    "--cli-dir-name",
                    "--cloud-code-endpoint",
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
            efforts: strings(&["none", "low", "medium", "high", "xhigh", "max"]),
            // Each conversation's full transcript: one line per model call with its tokens.
            protected: crate::strings(&[".gemini/settings.json", ".gemini/config/", ".gemini/antigravity-cli/settings.json"]),
            // `~/.gemini/config/skills/`: Antigravity's global discovery directory (already protected).
            skills: strings(&[".gemini/config/skills/"]),
            shell_mediated: true,
            probe: strings(&["--help"]),
            own_env: strings(&["AGY_"]),
            headless: strings(&["-p", "{prompt}", "--output-format", "json"]),
            credentials: Vec::new(),
            sign_in: true,
            account_commands: Vec::new(),
            usage: vec![UsageSource { glob: ".gemini/antigravity-cli/brain/*/.system_generated/logs/transcript_full.jsonl".into(), sqlite: None }],
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            instructions: strings(&["GEMINI.md", "AGENTS.md"]),
            model_limits: AGY_MODELS.iter().map(AgyModel::limit).collect(),
            // cpt's servers are in the mcp_config.json cpt writes; nothing else is loaded.
            mcp: Some(McpLoading::default()),
            // Conversations and transcripts; excludes OAuth tokens in antigravity-cli/.
            memory: strings(&[".gemini/antigravity-cli/brain/"]),
            home_private: strings(&[".gemini/"]),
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
            "run_workflow" => Reach::Refuse("workflows are off: they run Python and child agents outside the compartment's rules".into()),
            "schedule" => Reach::Refuse("scheduled timers and crons are off in a compartment session".into()),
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
                cache_write: tokens(&v["cache_write_tokens"]).max(tokens(&v["cache_creation_tokens"])),
                cache_write_1h: tokens(&v["cache_write_1h_tokens"]),
                web_searches: tokens(&v["web_search_requests"]).max(tokens(&v["grounding_queries"])),
                speed: v["speed"].as_str().or_else(|| v["service_tier"].as_str()).filter(|s| !s.is_empty() && *s != "standard").map(str::to_owned),
                geo: v["inference_geo"]
                    .as_str()
                    .or_else(|| v["region"].as_str())
                    .or_else(|| v["location"].as_str())
                    .filter(|g| !g.is_empty() && *g != "global")
                    .map(str::to_owned),
                batch: v["batch"].as_bool().unwrap_or(false),
                ..Usage::default()
            })
            .collect())
    }

    /// Its ACP server (`agy acp`); cpt ask resumes with `session/load`.
    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Some((strings(&["acp"]), AskProtocol::Acp))
    }

    fn install_paths(&self) -> Vec<String> {
        strings(&["~/.local/bin/agy", "~/.antigravity/bin/agy"])
    }

    fn explain_failure(&self, error: &str) -> Option<String> {
        (error.contains("Not logged in") || error.contains("agy login") || error.contains("Authentication required") || error.contains("unauthenticated")).then(
            || {
                "Not logged in. Start `cpt run --llm agy` in this compartment and sign in interactively. Use the connection name for a named connection."
                    .to_owned()
            },
        )
    }

    fn usage_limit(&self, error: &str) -> Option<crate::UsageLimit> {
        let e = error.to_lowercase();
        if !(e.contains("5-hour usage limit") || e.contains("usage limit") || e.contains("non_retryable_quota_exceeded") || e.contains("quota exceeded")) {
            return None;
        }
        let named = e.split("resets ").nth(1).map(|t| t.strip_prefix("at ").unwrap_or(t));
        Some(crate::UsageLimit { resets: named.and_then(super::claude::time_of_day) })
    }
}

/// `settings.json`: deny rules for what the compartment closes (its file tools also go
/// through the hook), the model the person chose, telemetry off, and no default
/// customizations of Antigravity's that would bring in rules or skills from elsewhere.
fn settings(r: &Rules) -> Value {
    let mut deny: Vec<String> = vec!["command(*)".into()];
    if !r.web {
        deny.push("read_url(*)".into());
    }
    deny.extend(r.hidden.iter().map(|p| format!("read_file({p})")));
    deny.extend(r.hidden.iter().chain(&r.read_only).map(|p| format!("write_file({p})")));
    for f in [".agents", ".agent", "_agents", "_agent"] {
        deny.push(format!("write_file({}/{f})", r.dir));
    }
    let mut s = json!({
        "permissions": { "allow": [], "ask": [], "deny": deny },
        "trustedWorkspaces": [],
        "allowNonWorkspaceAccess": true,
        "includeDefaultCustomizations": false,
        "disableTelemetry": true,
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
