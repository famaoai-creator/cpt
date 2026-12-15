//! Grok Build (`grok`), on this machine: its own `HOME` and `GROK_HOME` per compartment
//! (its sign-in, settings and sessions), cpt's hooks, the cpt MCP server and the label's
//! connectors in `config.toml`. Grok's `managed_config.toml` is the console's to write (a
//! signed-in Grok replaces it), so cpt does not use it and turns its fetching off; folder
//! trust is off (`GROK_FOLDER_TRUST=0`) so that cpt's hooks run in every mode, and the
//! project files trust would have held back stop the launch or are not written (see
//! `refusals` and the deny rules). nothing read from Claude Code, Cursor or Codex settings, no memory,
//! no subagents, no plugins of its own.
//!
//! Grok's sandbox wraps the whole grok process, the hooks and the cpt MCP server with it,
//! so it would close cpt's own audit log and the files agreements open; and on macOS it
//! does not close the network of shell commands. So the shell is refused: Grok works with
//! its file tools, which the hook checks one call at a time (as Claude Code's are), the
//! cpt tools, and the connectors the label allows.
//!
//! Its hooks refuse with exit code 2 and the reason on stderr. A tool hook that cannot
//! start also denies the call (`failClosed`). A personal My Machines worker (any plan,
//! `auto_start`) and an Enterprise any-repo door (`any_repo`) are both off, and `worker`
//! is refused: either would run cloud agents on this machine, outside the hook.

use crate::{
    strings, tokens, unix_of_rfc3339, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading, ModelLimit, Reach, Refusals, Rules, Usage,
    UsageSource,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug)]
pub struct Grok;

// Grok Build and API models (docs.grok.com/developers/pricing, 2026-12-08).
// id, context, tier, prompt / completion / cache_read (USD per billion tokens),
// long_scale_halves (4 = 2× all rates from 200k; 3 = 1.5× of the listed rates, Fast).
// The first model in each tier is the default for roles requesting that tier
// (`model_tier`); put the cheaper id first so "fast" does not pick Build Fast.
const GROK_MODELS: &[(&str, u64, &str, u64, u64, u64, u64)] = &[
    ("grok-4.7-build", 500_000, "deep", 2_000, 6_000, 500, 4),
    ("grok-4.7", 500_000, "deep", 2_000, 6_000, 500, 4),
    ("grok-4.6", 500_000, "balanced", 2_000, 6_000, 500, 4),
    ("grok-4.5", 500_000, "balanced", 2_000, 6_000, 300, 4),
    ("grok-4.3", 1_000_000, "fast", 1_250, 2_500, 200, 4),
    ("grok-4.7-build-fast", 500_000, "fast", 4_000, 12_000, 1_000, 3),
];

/// Keys of `config.toml` cpt writes: a contract may not set them.
const RESERVED: &[&str] = &[
    "hooks",
    "mcp_servers",
    "mcp",
    "permission",
    "sandbox",
    "compat",
    "features",
    "memory",
    "memory_v2",
    "subagents",
    "plugins",
    "skills",
    "relay",
    "telemetry",
    "cli",
    "ui",
    "models",
    "toolset",
    "shell_environment_policy",
    "worker",
    "cursor_worker",
    "auto_mode",
    "default_auto_mode",
    "disable_web_search",
];

/// The shell, by every name Grok gives it.
const SHELL: &[&str] = &["run_terminal_command", "run_terminal_cmd", "Bash", "Shell", "monitor"];

/// Plans, questions, to-do lists, listing MCP tools.
const INSIDE: &[&str] =
    &["todo_write", "TodoWrite", "ask_user_question", "AskUserQuestion", "enter_plan_mode", "exit_plan_mode", "ExitPlanMode", "search_tool"];

fn home(r: &Rules) -> String {
    format!("{}/.grok", r.agent_home)
}

impl Adapter for Grok {
    fn media_job(&self, output: &str) -> Option<crate::MediaJob> {
        let tool = match output {
            "image" => "image_gen",
            "video" => "video_gen",
            _ => return None,
        };
        Some(crate::MediaJob {
            accepts_reference: false,
            reference_args: &[],
            home_var: "GROK_HOME",
            env: &[],
            auth_sets: &[&[crate::MediaAuthFile { source: ".grok/auth.json", target: "auth.json", optional: false }]],
            files: Vec::new(),
            output_dirs: &[],
            tool,
            args: &[
                "--prompt-file",
                "prompt.txt",
                "--tools",
                "{tool}",
                "--allow",
                "{tool}",
                "--no-memory",
                "--disable-web-search",
                "--no-subagents",
                "--output-format",
                "json",
            ],
        })
    }

    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: false,
            name: "grok".into(),
            display: "Grok Build".into(),
            home_suffix: ".grok".into(),
            program: "grok".into(),
            program_var: "CPT_GROK".into(),
            reserved_settings: strings(RESERVED),
            refusals: Refusals {
                subcommands: strings(&[
                    "agent-host",
                    "ah",
                    "automations",
                    "bedrock",
                    "clone",
                    "cloud",
                    "dashboard",
                    "env",
                    "leader",
                    "mcp",
                    "persist",
                    "plugin",
                    "setup",
                    "trace",
                    "generate-rule",
                    "memory",
                    "rule",
                    "team",
                    "update",
                    "worker",
                    "worktree",
                    "wrap",
                ]),
                flags: strings(&[
                    "--add-dir",
                    "--agent",
                    "--agents",
                    "--allow",
                    "--allowedTools",
                    "--allowed-tools",
                    "--always-approve",
                    "--yolo",
                    "--cwd",
                    "--leader-socket",
                    "--permission-mode",
                    "-m",
                    "--model",
                    "--reasoning-effort",
                    "--effort",
                    "--memory-flush",
                    "--plugin-dir",
                    "--ref",
                    "--restore-code",
                    "--rules",
                    "--sandbox",
                    "--system-prompt",
                    "--system-prompt-file",
                    "--system-prompt-override",
                    "--tools",
                    "--trust",
                    "--agent-profile",
                    "--leader",
                    "--no-leader",
                    "-w",
                    "--worktree",
                    "--worktree-ref",
                ]),
                // `grok agent stdio`, for cpt ask.
                ask_only: strings(&["agent"]),
                // Grok reads these from the folders up to the repository root; their MCP
                // servers, permissions, hooks, sandbox profiles and agents would sit beside
                // or above cpt's.
                project_files: strings(&[
                    ".grok/config.toml",
                    ".grok/hooks",
                    ".grok/sandbox.toml",
                    ".grok/agents",
                    ".grok/plugins",
                    ".grok/workflows",
                    ".grok/personas",
                    ".mcp.json",
                    // With folder trust off these still load when compatibility scanning is on.
                    ".cursor/hooks.json",
                    ".cursor/mcp.json",
                    ".claude/settings.json",
                    ".claude/settings.local.json",
                ]),
                why: "cpt sets it from the compartment's rules, or it would run outside them (other folders, permission modes, \
                      sandbox profiles, plugins, a system prompt, cloud agents, a personal or Enterprise worker, or project \
                      settings beside cpt's); choose a model with cpt run --model and an effort with --effort"
                    .into(),
            },
            cwd_env: None,
            efforts: strings(&["none", "minimal", "low", "medium", "high", "xhigh", "max"]),
            // Its sessions, by folder (older builds) or kept by its agent host.
            protected: crate::strings(&[".grok/config.toml", ".grok/settings.json", ".grok/hooks/"]),
            skills: Vec::new(),
            shell_mediated: true,
            probe: strings(&["--version"]),
            own_env: Vec::new(),
            headless: Vec::new(),
            credentials: Vec::new(),
            sign_in: true,
            usage: vec![
                UsageSource { glob: ".grok/sessions/*/*/usage.json".into(), sqlite: None },
                UsageSource { glob: ".grok/agent-host/sessions/*/usage.json".into(), sqlite: None },
            ],
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            // Its project rules guide adds .claude/CLAUDE.local.md and the .md files of .cursor/rules.
            instructions: strings(&[
                "AGENTS.md",
                "AGENT.md",
                "CLAUDE.md",
                "CLAUDE.local.md",
                ".claude/CLAUDE.md",
                ".claude/CLAUDE.local.md",
                ".claude/rules",
                ".cursorrules",
                ".cursor/rules",
                ".grok/rules",
            ]),
            model_limits: GROK_MODELS
                .iter()
                .map(|&(model, context, tier, prompt, completion, cache_read, long_scale_halves)| ModelLimit {
                    price: Some(crate::pricing::ListPrice {
                        prompt,
                        completion,
                        cache_read,
                        cache_write: prompt, // xAI bills cache writes at the input rate.
                        cache_write_1h: None,
                        long_context_from: Some(200_000),
                        long_scale_halves: Some(long_scale_halves),
                    }),
                    model: model.into(),
                    context,
                    output: None,
                    tier: Some(tier.into()),
                })
                .collect(),
            // cpt's servers are in the config cpt writes; a project's .mcp.json stops the
            // launch (refusals.project_files).
            mcp: Some(McpLoading::default()),
            memory: Vec::new(),
            home_private: Vec::new(),
            endpoint_setting: None,
        }
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        let mut notes = Vec::new();
        if r.claude_ai {
            notes.push("claude.ai:  not used by Grok Build".to_owned());
        }
        notes.push(format!("web:        {}", if r.web { "Grok web fetch and search" } else { "closed" }));
        notes.push(
            "tools:      file tools, cpt, allowed connectors; the shell is refused (Grok's sandbox cannot hold it here); subagents, memory and plugins off"
                .to_owned(),
        );
        if let Some((k, _)) = r.hook_env.iter().find(|(_, v)| v.contains('\'')) {
            return Err(format!("{k} contains a single quote"));
        }
        let prefix: String = r.hook_env.iter().map(|(k, v)| format!("{k}='{v}' ")).collect();
        let hook = format!("{prefix}{}", r.hook_command);
        let config = config(r, &hook)?;
        let files = vec![(format!("{}/config.toml", home(r)), config.clone())];
        let mut env = vec![("HOME".to_owned(), r.agent_home.clone()), ("GROK_HOME".to_owned(), home(r))];
        // Settings of other agents in the (new) home: read none.
        for v in ["CLAUDE", "CURSOR"] {
            for part in ["AGENTS", "HOOKS", "MCPS", "RULES", "SKILLS"] {
                env.push((format!("GROK_{v}_{part}_ENABLED"), "false".into()));
            }
        }
        for (k, v) in [
            ("GROK_FOLDER_TRUST", "0"),
            ("GROK_MEMORY", "0"),
            ("GROK_SUBAGENTS", "0"),
            ("GROK_CAMPAIGNS", "0"),
            ("GROK_DISABLE_AUTOUPDATER", "1"),
            ("GROK_DISABLE_EXPERIMENTS", "1"),
            ("DISABLE_TELEMETRY", "1"),
            ("DISABLE_ERROR_REPORTING", "1"),
        ] {
            env.push((k.into(), v.into()));
        }
        let mut args = vec!["--no-memory".to_owned(), "--no-subagents".to_owned()];
        if let Some(m) = &r.model {
            args.extend(["--model".to_owned(), m.clone()]);
        }
        if let Some(e) = &r.effort {
            args.extend(["--reasoning-effort".to_owned(), e.clone()]);
        }
        let settings: Value = toml::from_str::<toml::Table>(&config).ok().and_then(|t| serde_json::to_value(t).ok()).unwrap_or(Value::Null);
        Ok(Launch { files, env, args, notes, settings, mcp: json!({ "mcpServers": r.servers }) })
    }

    fn classify(&self, tool: &str, ti: &Value, cwd: &Path) -> Result<Reach, String> {
        let path = |keys: &[&str]| crate::path_in(ti, keys);
        Ok(match tool {
            t if SHELL.contains(&t) => Reach::Refuse(
                "the compartment does not run Grok Build's shell: its sandbox cannot hold shell commands here; use the file tools and the cpt tools".into(),
            ),
            "read_file" | "Read" => {
                Reach::Files(vec![(Access::Read, path(&["target_file", "file_path", "path"]).ok_or_else(|| format!("{tool} without a path"))?)])
            }
            "write" | "Write" | "search_replace" | "Edit" | "MultiEdit" | "StrReplace" => {
                Reach::Files(vec![(Access::Write, path(&["file_path", "target_file", "path"]).ok_or_else(|| format!("{tool} without a path"))?)])
            }
            "grep" | "Grep" => Reach::Files(vec![(Access::Read, path(&["path"]).unwrap_or_else(|| cwd.to_path_buf()))]),
            "list_dir" | "LS" | "Glob" | "glob" => {
                let base = path(&["target_directory", "path"]).unwrap_or_else(|| cwd.to_path_buf());
                crate::glob_reach(base, ti["pattern"].as_str().or_else(|| ti["glob"].as_str()))
            }
            "web_fetch" | "web_search" | "WebFetch" | "WebSearch" => Reach::Connection(crate::WEB.into()),
            // The MCP meta-tool names the tool it calls as `server__tool`.
            "use_tool" => match ti["tool_name"].as_str().and_then(server_of) {
                Some("cpt") => Reach::Inside,
                Some(s) => Reach::Connection(s.into()),
                None => Reach::McpServer(None),
            },
            "spawn_subagent" | "Task" | "Agent" | "send_subagent_message" | "SendToAgent" => {
                Reach::Refuse("subagents are off: cpt does not see whether its hooks reach them".into())
            }
            "send_feedback" => Reach::Refuse("feedback would send the session's data outside the compartment's connections".into()),
            "image_gen" | "image_edit" | "video_gen" => {
                Reach::Refuse("image and video tools send the session's data to a service outside the compartment's connections".into())
            }
            t if INSIDE.contains(&t) => Reach::Inside,
            t => match server_of(t) {
                Some("cpt") => Reach::Inside,
                Some(s) => Reach::Connection(s.into()),
                None => Reach::Unknown,
            },
        })
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        match deny {
            // Exit 2 refuses; the first line of stderr is the reason.
            Some(reason) => HookOut { stdout: None, stderr: Some(reason.replace('\n', " ")), exit: 2 },
            None => HookOut::default(),
        }
    }

    /// Its ACP server (`grok agent stdio`); cpt ask resumes with `session/load`.
    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Some((strings(&["agent", "stdio"]), AskProtocol::Acp))
    }

    /// `usage.json` of a session: per turn, per model, the tokens (input counts the cache
    /// reads and writes, output the reasoning).
    fn usage(&self, _source: usize, _file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        let Ok(v) = serde_json::from_str::<Value>(&records.join("\n")) else { return Ok(Vec::new()) };
        let session = v["sessionId"].as_str().map(str::to_owned);
        let mut out = Vec::new();
        for t in v["turns"].as_array().into_iter().flatten() {
            let n = t["turnNumber"].as_u64().unwrap_or_default();
            let time = t["endedAt"].as_str().and_then(unix_of_rfc3339);
            for (model, u) in t["modelUsage"].as_object().into_iter().flatten() {
                let (read, written) = (tokens(&u["cachedReadTokens"]), tokens(&u["cacheCreationTokens"]));
                // Headless / usage.json may name web searches either way; the count is
                // attributed to the active model (other rows stay 0).
                let web = tokens(&u["webSearchRequests"]).max(tokens(&u["web_search_requests"]));
                let tier = u["serviceTier"].as_str().or_else(|| u["service_tier"].as_str());
                let geo = u["inferenceGeo"]
                    .as_str()
                    .or_else(|| u["inference_geo"].as_str())
                    .or_else(|| u["region"].as_str())
                    .filter(|g| !g.is_empty() && *g != "global")
                    .map(|g| if g.eq_ignore_ascii_case("us") || g.starts_with("us-") { "us".into() } else { g.to_owned() });
                out.push(Usage {
                    conversation: session.clone(),
                    id: Some(format!("{}:{n}:{model}", session.as_deref().unwrap_or_default())),
                    time,
                    model: Some(model.clone()),
                    input: tokens(&u["inputTokens"]).saturating_sub(read + written),
                    output: tokens(&u["outputTokens"]),
                    cache_read: read,
                    cache_write: written,
                    web_searches: web,
                    speed: (tier == Some("priority")).then(|| "priority".into()),
                    geo,
                    batch: u["batch"].as_bool().unwrap_or(false),
                    ..Usage::default()
                });
            }
        }
        Ok(out)
    }

    /// Cursor Agent's own build prints a date (`2026.12.10-…`). Grok prints `grok …`,
    /// including the unified build that also installs as `cursor-agent`.
    fn program_version(&self, line: &str) -> Result<(), String> {
        let first = line.split_whitespace().next().unwrap_or("");
        let cursor = !line.contains("grok") && first.chars().next().is_some_and(|c| c.is_ascii_digit());
        if cursor {
            Err("this program is Cursor Agent, not Grok Build. Run it with `cpt run --llm cursor`".into())
        } else {
            Ok(())
        }
    }
}

/// The server of an MCP tool name: `mcp__server__tool` or Grok's `server__tool`.
fn server_of(t: &str) -> Option<&str> {
    let t = t.strip_prefix("mcp__").unwrap_or(t);
    let (s, rest) = t.split_once("__")?;
    (!s.is_empty() && !rest.is_empty()).then_some(s)
}

fn toml_of(v: &Value) -> Result<toml::Value, String> {
    toml::Value::try_from(v).map_err(|e| format!("cannot express {v} in TOML: {e}"))
}

/// `config.toml`: the MCP servers (cpt and the label's connectors), always-approve (the
/// hook decides; deny rules for the shell and subagents stand), nothing from other agents'
/// settings, no memory, subagents, plugins of its own, telemetry, relay or updates.
fn config(r: &Rules, hook: &str) -> Result<String, String> {
    let mut servers = toml::Table::new();
    for (name, s) in &r.servers {
        let mut t = toml::Table::new();
        for k in ["command", "args", "env", "url", "headers"] {
            if let Some(v) = s.get(k).filter(|v| !v.is_null()) {
                t.insert(k.into(), toml_of(v)?);
            }
        }
        servers.insert(name.clone(), toml::Value::Table(t));
    }
    let compat = |keys: &[&str]| -> toml::Value { toml::Value::Table(keys.iter().map(|k| (k.to_string(), toml::Value::Boolean(false))).collect()) };
    let all = ["agents", "hooks", "mcps", "rules", "skills"];
    let mut deny = vec!["Bash".to_owned(), "Task".to_owned()];
    deny.extend(r.hidden.iter().flat_map(|p| [format!("Read({p}/**)"), format!("Edit({p}/**)")]));
    deny.extend(r.read_only.iter().flat_map(|p| [format!("Edit({p})"), format!("Edit({p}/**)")]));
    // Project settings Grok would load (trust is off).
    let d = &r.dir;
    for f in [".grok/**", ".mcp.json", ".claude/**", ".cursor/**", ".agents/**"] {
        deny.extend([format!("Edit({d}/{f})"), format!("Edit({d}/**/{f})")]);
    }
    if !r.web {
        deny.extend(["WebFetch".to_owned(), "WebSearch".to_owned()]);
    }
    let mut t: toml::Table = toml::from_str(
        "[ui]\npermission_mode = \"bypassPermissions\"\n\
         [cli]\nauto_update = false\nuse_leader = false\n\
         [memory_v2]\nenabled = false\n\
         [subagents]\nenabled = false\n\
         [features]\ntelemetry = false\ncampaigns = false\ncloud_agents = false\nmanaged_config = false\n\
         cursor_hook_entries = false\ncursor_relay_login = false\nfeedback = false\n\
         image_gen = false\nvideo_gen = false\nweb_fetch = false\n\
         [relay]\nenabled = false\n\
         [auto_mode]\nenabled = false\n\
         [cursor_worker]\nauto_start = false\nany_repo = false\n\
         [worker]\nauto_start = false\nany_repo = false\n",
    )
    .map_err(|e| e.to_string())?;
    if r.web {
        if let Some(features) = t.get_mut("features").and_then(|v| v.as_table_mut()) {
            features.insert("web_fetch".into(), toml::Value::Boolean(true));
        }
    }
    // A personal My Machines worker (`auto_start`, any plan) and an Enterprise any-repo
    // door (`any_repo`) both register this machine with Cursor. `[worker]` is the alias
    // that wins when the same file sets both tables, so both are off.
    t.insert("default_auto_mode".into(), toml::Value::Boolean(false));
    t.insert("disable_web_search".into(), toml::Value::Boolean(!r.web));
    t.insert(
        "compat".into(),
        toml::Value::Table(
            [("claude".to_owned(), compat(&all)), ("cursor".to_owned(), compat(&all)), ("codex".to_owned(), compat(&["hooks", "skills"]))]
                .into_iter()
                .collect(),
        ),
    );
    let mut permission = toml::Table::new();
    permission.insert("deny".into(), toml_of(&json!(deny))?);
    t.insert("permission".into(), toml::Value::Table(permission));
    t.insert("mcp_servers".into(), toml::Value::Table(servers));
    t.insert("hooks".into(), toml_of(&hooks(hook)["hooks"])?);
    for (k, v) in &r.llm_settings {
        t.insert(k.clone(), toml_of(v)?);
    }
    toml::to_string(&t).map_err(|e| format!("cannot write Grok config: {e}"))
}

/// cpt's hook on the session's start and end, every tool, and the stop.
fn hooks(hook: &str) -> Value {
    // Grok runs a tool whose hook fails to start (its error is not exit code 2): a hook
    // that cannot run says no instead.
    let checked = format!("{hook} || exit 2");
    let h = |timeout: u64, matcher: Option<&str>| {
        let command = if matcher.is_some() { checked.as_str() } else { hook };
        // `failClosed` is read on PreToolUse only: a hook that cannot start denies the call.
        // On the other events the field is ignored.
        let mut e = json!({ "hooks": [{ "type": "command", "command": command, "timeout": timeout, "failClosed": matcher.is_some() }] });
        if let Some(m) = matcher {
            e["matcher"] = json!(m);
        }
        e
    };
    json!({ "hooks": {
        "SessionStart": [h(30, None)],
        "SessionEnd": [h(10, None)],
        "PreToolUse": [h(30, Some("*"))],
        // Before it stops: messages other sessions sent it (see cpt's mail).
        "Stop": [h(30, None)],
    }})
}
