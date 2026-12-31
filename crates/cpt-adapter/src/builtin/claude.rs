//! Claude Code: its own `CLAUDE_CONFIG_DIR` per compartment, cpt's settings file
//! (`--settings`: hooks, permission rules, sandbox) and MCP file (`--mcp-config`).
//!
//! Claude Code's sandbox (Seatbelt on macOS, bubblewrap on Linux) covers `Bash` and every
//! process it starts; the hook covers the file tools, which run outside it.

use crate::{
    claude_deny, glob_reach, mcp_server_of, path_in, strings, tokens, unix_of_rfc3339, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading,
    ModelLimit, Reach, Refusals, Rules, Usage, UsageSource,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug)]
pub struct Claude;

/// Settings an LLM contract may not set.
const RESERVED: &[&str] = &[
    "hooks",
    "permissions",
    "sandbox",
    "mcpServers",
    "enabledMcpjsonServers",
    "disableAllHooks",
    "model",
    "effortLevel",
    "syncClaudeAiSkills",
    "syncClaudeAiPlugins",
];

/// Tools that reach nothing outside the session: the shell (confined by the sandbox),
/// subagents (they run as the same session, through the hook), plans, to-dos and
/// questions to the person.
/// The shell: its sandbox holds it (see Reach::Shell).
const SHELL: &[&str] = &["Bash", "BashOutput", "KillShell"];

const INSIDE: &[&str] = &[
    "Task",
    "Agent",
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
    "TaskOutput",
    "TaskStop",
    "TodoWrite",
    "EnterPlanMode",
    "ExitPlanMode",
    "AskUserQuestion",
    "ToolSearch",
    "Skill",
];

/// Context windows of the Claude models (platform.claude.com, models overview, 2026-12):
/// id, input tokens, output tokens, USD per billion input tokens, and what a cache read's rate
/// is the input rate divided by.
/// https://platform.claude.com/docs/en/about-claude/pricing (2026-12-23)
/// The newest of a tier comes first: a role's `model_tier` takes the first that fits.
const CLAUDE_MODELS: &[(&str, u64, u64, u64, u64)] = &[
    ("claude-fable-5-2", 1_000_000, 128_000, 8_000, 40),
    ("claude-fable-5-1", 1_000_000, 128_000, 10_000, 40),
    ("claude-fable-5", 1_000_000, 128_000, 10_000, 10),
    ("claude-mythos-5-2", 1_000_000, 128_000, 8_000, 40),
    ("claude-mythos-5-1", 1_000_000, 128_000, 10_000, 40),
    ("claude-mythos-5", 1_000_000, 128_000, 10_000, 10),
    ("claude-opus-5-6", 1_000_000, 128_000, 4_000, 20),
    ("claude-opus-5-5", 1_000_000, 128_000, 4_000, 20),
    ("claude-opus-5", 1_000_000, 128_000, 5_000, 10),
    ("claude-sonnet-5-6", 1_000_000, 128_000, 2_000, 20),
    ("claude-sonnet-5-5", 1_000_000, 128_000, 2_000, 20),
    ("claude-sonnet-5", 1_000_000, 128_000, 2_000, 10),
    ("claude-haiku-5-5", 1_000_000, 128_000, 100, 10),
    ("claude-opus-4-8", 1_000_000, 128_000, 5_000, 10),
    ("claude-opus-4-7", 1_000_000, 128_000, 5_000, 10),
    ("claude-opus-4-6", 1_000_000, 128_000, 5_000, 10),
    ("claude-sonnet-4-6", 1_000_000, 128_000, 3_000, 10),
    ("claude-opus-4-5", 200_000, 64_000, 5_000, 10),
    ("claude-opus-4-1", 200_000, 32_000, 15_000, 10),
    ("claude-opus-4", 200_000, 32_000, 15_000, 10),
    ("claude-sonnet-4-5", 200_000, 64_000, 3_000, 10),
    ("claude-sonnet-4", 200_000, 64_000, 3_000, 10),
    ("claude-haiku-4-5", 200_000, 64_000, 1_000, 10),
];

/// The divisor of `key`'s cache reads: that of the longest listed id its name contains, or the
/// usual tenth.
pub(crate) fn claude_cache_divisor(key: &str) -> u64 {
    let key = crate::pricing::skeleton(key);
    let listed = CLAUDE_MODELS.iter().filter(|m| key.contains(&crate::pricing::skeleton(m.0)));
    listed.max_by_key(|m| m.0.len()).map_or(10, |m| m.4)
}

/// Where a Claude model sits: Haiku is the fast one, Sonnet the balanced one, the rest deep.
fn claude_tier(model: &str) -> &'static str {
    if model.contains("haiku") {
        "fast"
    } else if model.contains("sonnet") {
        "balanced"
    } else {
        "deep"
    }
}

fn limit_of(&(m, context, output, prompt, cache_divisor): &(&str, u64, u64, u64, u64)) -> ModelLimit {
    ModelLimit {
        model: m.into(),
        context,
        output: Some(output),
        tier: Some(claude_tier(m).into()),
        price: Some(crate::pricing::ListPrice {
            prompt,
            completion: prompt * 5,
            cache_read: prompt / cache_divisor,
            cache_write: prompt * 5 / 4,
            cache_write_1h: Some(prompt * 2),
            long_context_from: None,
            long_scale_halves: None,
        }),
    }
}

/// Shared lookup so other adapters exposing partner Claude models stay in lockstep.
pub(crate) fn model_limit(id: &str) -> Option<ModelLimit> {
    CLAUDE_MODELS.iter().find(|(m, ..)| *m == id).map(limit_of)
}

/// The usage on one transcript line of Claude Code (also Claude Code's `result` events).
pub fn claude_usage(v: &Value) -> Option<Usage> {
    let m = &v["message"];
    let u = m.get("usage").filter(|u| u.is_object())?;
    let hour = tokens(&u["cache_creation"]["ephemeral_1h_input_tokens"]);
    let written = tokens(&u["cache_creation_input_tokens"]);
    let id = match (m["id"].as_str(), v["requestId"].as_str()) {
        (None, None) => v["uuid"].as_str().map(str::to_owned),
        (a, b) => Some(format!("{}:{}", a.unwrap_or_default(), b.unwrap_or_default())),
    };
    Some(Usage {
        conversation: v["sessionId"].as_str().map(str::to_owned),
        id,
        time: v["timestamp"].as_str().and_then(unix_of_rfc3339),
        model: m["model"].as_str().filter(|m| !m.starts_with('<')).map(str::to_owned),
        input: tokens(&u["input_tokens"]),
        output: tokens(&u["output_tokens"]),
        cache_read: tokens(&u["cache_read_input_tokens"]),
        cache_write: written.saturating_sub(hour),
        cache_write_1h: hour,
        web_searches: tokens(&u["server_tool_use"]["web_search_requests"]),
        speed: u["speed"].as_str().map(str::to_owned),
        geo: u["inference_geo"].as_str().map(str::to_owned),
        batch: false,
        cumulative: false,
        run: None,
    })
}

impl Adapter for Claude {
    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: false,
            name: "claude".into(),
            display: "Claude Code".into(),
            // Claude Code's folders came first: `<state>/agents/<compartment>`.
            home_suffix: String::new(),
            program: "claude".into(),
            program_var: "CPT_CLAUDE".into(),
            reserved_settings: strings(RESERVED),
            refusals: Refusals {
                subcommands: strings(&["mcp", "gateway", "install", "update", "upgrade", "ultrareview", "attach", "respawn"]),
                flags: strings(&[
                    "--settings",
                    "--setting-sources",
                    "--mcp-config",
                    "--dangerously-skip-permissions",
                    "--allow-dangerously-skip-permissions",
                    "--add-dir",
                    "--bare",
                    "--safe-mode",
                    "--plugin-dir",
                    "--plugin-url",
                    "--chrome",
                    "--ide",
                    "--cloud",
                    "--teleport",
                    "--remote-control",
                    "--desktop",
                    "--bg",
                    "--background",
                    "--environment",
                    "--model",
                    "--effort",
                    "--fallback-model",
                ]),
                why: "cpt sets it from the compartment's rules, or it would leave them (other settings or MCP \
                      servers, no hooks or permissions, more folders, the browser, the IDE, cloud or background \
                      sessions); choose a model with cpt run --model / --effort"
                    .into(),
                ..Refusals::default()
            },
            efforts: strings(&["low", "medium", "high", "xhigh", "max"]),
            // Transcripts too: what a session used is counted from them.
            protected: crate::strings(&["settings.json", "settings.local.json", ".claude.json", "plugins/", "projects/*/*.jsonl"]),
            // `CLAUDE_CONFIG_DIR/skills`: the person's skills.
            skills: crate::strings(&["skills/"]),
            shell_mediated: false,
            probe: strings(&["--version"]),
            own_env: strings(&["CLAUDECODE", "CLAUDE_"]),
            headless: strings(&["-p", "{prompt}", "--permission-mode", "acceptEdits", "--output-format", "json"]),
            credentials: strings(&["ANTHROPIC_", "AWS_", "VERTEX", "GOOGLE_APPLICATION_CREDENTIALS"]),
            sign_in: true,
            account_commands: strings(&["auth"]),
            usage: vec![UsageSource { glob: "projects/**/*.jsonl".into(), sqlite: None }],
            // Its transcripts and its memory per project; its sign-in (.credentials.json) and
            // settings are elsewhere in the folder.
            memory: strings(&["projects/"]),
            // Its own folder and settings file when cpt does not start it.
            home_private: strings(&[".claude/", ".claude.json"]),
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            instructions: strings(&[
                "CLAUDE.md",
                "CLAUDE.local.md",
                ".claude/CLAUDE.md",
                ".claude/rules",
                ".claude/skills",
                ".claude/agents",
                ".claude/commands",
            ]),
            model_limits: CLAUDE_MODELS.iter().map(limit_of).collect(),
            // Without --strict-mcp-config (kept off while the claude.ai connectors are), it also
            // starts the servers of .mcp.json files up to / and of its folder's .claude.json.
            mcp: Some(McpLoading {
                project_files: strings(&[".mcp.json"]),
                config_arg: Some("--mcp-config".into()),
                strict_arg: Some("--strict-mcp-config".into()),
            }),
            ..Describe::default()
        }
    }

    /// The backends Claude Code can talk to: an API key (through a helper, never in the
    /// file), Bedrock by an AWS profile, Vertex, and local servers that speak the
    /// Anthropic API.
    fn detect(&self) -> Vec<crate::detect::Sign> {
        use crate::detect::Sign;
        let server = |name: &str, port: u16, path: &str| {
            Sign::Server {
            name: name.into(),
            port,
            path: path.into(),
            detail: "model '${model}' on localhost:${port} (data stays on this machine; Claude Code needs the server's Anthropic-compatible API)".into(),
            connection: "[${name}]\nkind = \"llm\"\nenv = { ANTHROPIC_BASE_URL = \"http://localhost:${port}\", ANTHROPIC_AUTH_TOKEN = \"${server}\" }\nmodel = \"${model}\"\nmodels = [\"${model}\"]\n".into(),
        }
        };
        vec![
            Sign::Env {
                name: "anthropic-api".into(),
                any: strings(&["ANTHROPIC_API_KEY"]),
                detail: "ANTHROPIC_API_KEY is set (value not shown)".into(),
                connection: Some(
                    "[anthropic-api]\nkind = \"llm\"\n# keep the key out of this file: store it in the keychain under cpt-anthropic-api\n\
                     settings = { apiKeyHelper = \"security find-generic-password -s cpt-anthropic-api -w\" }\n"
                        .into(),
                ),
            },
            Sign::Profiles {
                name: "bedrock".into(),
                file: ".aws/config".into(),
                prefix: "profile ".into(),
                detail: "AWS profile '${profile}' in ~/.aws/config (Bedrock, if the account has it)".into(),
                connection: "[${name}]\nkind = \"llm\"\nenv = { CLAUDE_CODE_USE_BEDROCK = \"1\", AWS_PROFILE = \"${profile}\" }\n".into(),
            },
            Sign::Env {
                name: "vertex".into(),
                any: strings(&["CLAUDE_CODE_USE_VERTEX", "ANTHROPIC_VERTEX_PROJECT_ID"]),
                detail: "Vertex AI settings in the environment".into(),
                connection: Some(
                    "[vertex]\nkind = \"llm\"\nenv = { CLAUDE_CODE_USE_VERTEX = \"1\", ANTHROPIC_VERTEX_PROJECT_ID = \"${ANTHROPIC_VERTEX_PROJECT_ID:-<project>}\", CLOUD_ML_REGION = \"${CLOUD_ML_REGION:-<region>}\" }\n"
                        .into(),
                ),
            },
            server("ollama", 11434, "/api/tags"),
            server("lmstudio", 1234, "/v1/models"),
            server("llamacpp", 8080, "/v1/models"),
        ]
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        let notes = vec![
            format!("claude.ai:  {}", if r.claude_ai { "connectors kept" } else { "connectors off" }),
            format!("web:        {}", if r.web { "WebFetch and WebSearch" } else { "closed" }),
            "tools:      file tools, shell, cpt, allowed connectors and web; any other tool is refused".to_owned(),
        ];
        let hook = json!([{ "type": "command", "command": r.hook_command }]);
        // Claude Code writes an absolute path in a rule with a leading `//`.
        let mut deny: Vec<String> = r.tool_closed_dirs.iter().map(|p| format!("Read(/{p}/**)")).collect();
        deny.extend(r.tool_closed_files.iter().map(|p| format!("Read(/{p})")));
        if r.no_shell {
            deny.push("Bash".into());
        }
        if r.no_subagents {
            deny.extend(strings(&["Agent", "Task"]));
        }
        if !r.web {
            deny.extend(["WebFetch".to_owned(), "WebSearch".to_owned()]);
        }
        // The cpt MCP tools check the compartment themselves. Folders an agreement opens
        // are read with the file tools without asking (the hook still decides and
        // records), so a headless session can use them too.
        let mut allow = vec!["mcp__cpt".to_owned()];
        for g in &r.granted {
            allow.extend(["Read", "Grep", "Glob"].iter().map(|t| format!("{t}(/{g}/**)")));
        }
        let mut settings = json!({
            "hooks": {
                "SessionStart": [{ "hooks": hook }],
                // Records the session's end; a session without one was aborted.
                "SessionEnd": [{ "hooks": hook }],
                // Every tool: the hook refuses the ones whose reach it does not know.
                "PreToolUse": [{ "matcher": "*", "hooks": hook }],
                // After a shell command: tag the files it wrote (see crate::diff).
                "PostToolUse": [{ "matcher": "Bash", "hooks": hook }],
                // Before it stops: messages other sessions sent it (see cpt's mail).
                "Stop": [{ "hooks": hook }],
            },
            // Project settings sit below these: they cannot turn the hooks or the permission
            // checks off.
            "disableAllHooks": false,
            // The account's claude.ai skills and plugins are the same in every compartment:
            // synced into the agent folder they would pass by the skills cpt places from
            // the compartment's knowledge (and the next launch stops on them, see
            // skills::place). Seen with Claude Code 2.1.341 after /login.
            "syncClaudeAiSkills": false,
            "syncClaudeAiPlugins": false,
            "permissions": { "deny": deny, "allow": allow, "disableBypassPermissionsMode": "disable" },
            "sandbox": {
                "enabled": true,
                "failIfUnavailable": true,
                "allowUnsandboxedCommands": false,
                "filesystem": {
                    "denyRead": r.closed,
                    "allowRead": r.reopened,
                    "denyWrite": r.read_only,
                },
                "network": { "allowedDomains": r.hosts },
            },
        });
        if let Value::Object(m) = &mut settings {
            m.extend(r.llm_settings.clone());
        }
        let mut env = vec![("CLAUDE_CONFIG_DIR".to_owned(), r.agent_home.clone())];
        if r.claude_ai {
            // claude.ai connectors connect in the background; without waiting, a session's
            // first turn (cpt ask) does not see them.
            env.push(("MCP_CONNECTION_NONBLOCKING".into(), "false".into()));
        }
        if !r.claude_ai {
            env.push(("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into()));
        }
        let mcp = json!({ "mcpServers": r.servers });
        let settings_file = format!("{}/{}.json", r.run_dir, r.compartment);
        let mcp_file = format!("{}/{}.mcp.json", r.run_dir, r.compartment);
        let pretty = |v: &Value| crate::pretty(v);
        let files = vec![(settings_file.clone(), pretty(&settings)), (mcp_file.clone(), pretty(&mcp))];
        // Only the compartment's own user settings (in its agent folder, which sessions do
        // not write) and cpt's: settings files in the project folders, which a session can
        // write, would otherwise be merged in at the next start (hooks, env, sandbox paths).
        // `--mcp-config` first: it takes every word up to the next flag, so at the end it would
        // take what the person adds (`cpt run -- auth login`) as more MCP files.
        let mut args = vec!["--mcp-config".into(), mcp_file, "--settings".into(), settings_file, "--setting-sources".into(), "user".into()];
        // Only cpt's servers: --strict-mcp-config. It also drops the claude.ai connectors
        // (verified with Claude Code 2.1.337), so when the label keeps them it is left out
        // and cpt run refuses to start while other server definitions are there (a
        // .mcp.json in the folders, servers in the compartment's .claude.json).
        if !r.claude_ai {
            args.push("--strict-mcp-config".into());
        }
        // Whether a connector's call goes on is cpt's to decide: the hook and, on the data path,
        // cpt's bridge (reads, effects, the rules). Claude Code's own question on top would
        // refuse every call of a session with nobody to answer it. Only the connectors cpt
        // starts for this launch, in the arguments: the compartment's sessions, whatever their
        // role, share the settings file. The claude.ai connectors pass no bridge, so they get
        // no standing entry: the hook says "allow" for each call it judged (`render_allow`).
        let connectors: Vec<String> = r.servers.keys().filter(|n| *n != "cpt").map(|n| format!("mcp__{n}")).collect();
        if !connectors.is_empty() {
            args.push(format!("--allowedTools={}", connectors.join(",")));
        }
        if let Some(m) = &r.model {
            args.extend(["--model".to_owned(), m.clone()]);
        }
        if let Some(e) = &r.effort {
            args.extend(["--effort".to_owned(), e.clone()]);
        }
        Ok(Launch { files, env, args, notes, settings, mcp })
    }

    fn classify(&self, tool: &str, ti: &Value, cwd: &Path) -> Result<Reach, String> {
        Ok(match tool {
            "Read" => Reach::Files(vec![(Access::Read, path_in(ti, &["file_path"]).ok_or("Read without file_path")?)]),
            "Write" | "Edit" | "MultiEdit" => Reach::Files(vec![(Access::Write, path_in(ti, &["file_path"]).ok_or("write tool without file_path")?)]),
            "NotebookEdit" => Reach::Files(vec![(Access::Write, path_in(ti, &["notebook_path"]).ok_or("NotebookEdit without notebook_path")?)]),
            "Grep" => Reach::Files(vec![(Access::Read, path_in(ti, &["path"]).unwrap_or_else(|| cwd.to_path_buf()))]),
            "Glob" => glob_reach(path_in(ti, &["path"]).unwrap_or_else(|| cwd.to_path_buf()), ti["pattern"].as_str()),
            "WebFetch" | "WebSearch" => Reach::Connection(crate::WEB.into()),
            t if t.starts_with("mcp__") => match mcp_server_of(t).unwrap_or_default() {
                "cpt" => Reach::Inside,
                // Each claude.ai connector is its own connection (`claude-ai:Gmail`).
                s if s.starts_with("claude_ai_") => Reach::Connection(format!("{}:{}", crate::CLAUDE_AI, &s["claude_ai_".len()..])),
                s => Reach::Connection(s.into()),
            },
            t if SHELL.contains(&t) => Reach::Shell,
            t if INSIDE.contains(&t) => Reach::Inside,
            _ => Reach::Unknown,
        })
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        // Exit 0 either way: the decision travels in the JSON.
        HookOut { stdout: deny.map(claude_deny), stderr: None, exit: 0 }
    }

    /// `permissionDecision: "allow"` for this one call: Claude Code then does not ask. With
    /// no answer (the hook failed, or was late) its own permission flow is what is left, and
    /// that refuses where nobody is there to answer.
    fn render_allow(&self, reason: &str) -> Option<HookOut> {
        Some(HookOut { stdout: Some(crate::claude_allow(reason)), stderr: None, exit: 0 })
    }

    fn ask(&self, resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        let mut a: Vec<String> = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--permission-mode", "acceptEdits"]
            .map(str::to_owned)
            .to_vec();
        if let Some(id) = resume {
            a.extend(["--resume".to_owned(), id.to_owned()]);
        }
        Some((a, AskProtocol::ClaudeStreamJson))
    }

    /// A transcript line per message part; each assistant message carries its model's
    /// usage, repeated on every part of it.
    fn usage(&self, _source: usize, _file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        Ok(records.iter().filter_map(|l| claude_usage(&serde_json::from_str(l).ok()?)).collect())
    }

    /// Claude Code says "Not logged in · Please run /login" when the compartment's folder has no
    /// sign-in: the turn ends at once with an empty answer.
    fn explain_failure(&self, error: &str) -> Option<String> {
        (error.contains("Not logged in") || error.contains("/login")).then(|| {
            "Not logged in. Run `cpt run --llm claude -- auth login` in this compartment, or use /login in its session. Use the connection name for a named connection."
                .to_owned()
        })
    }

    /// Claude Code says "You've hit your 5-hour limit · resets 4pm" (or "... resets 4:30pm")
    /// when the sign-in's plan is used up: every turn ends so until the time it names.
    fn usage_limit(&self, error: &str) -> Option<crate::UsageLimit> {
        let e = error.to_lowercase();
        if !((e.contains("hit your") && e.contains("limit")) || e.contains("usage limit")) {
            return None;
        }
        let named = e.split("resets ").nth(1).map(|t| t.strip_prefix("at ").unwrap_or(t));
        Some(crate::UsageLimit { resets: named.and_then(time_of_day) })
    }

    /// Claude Code puts a note in place of an MCP answer over its limit: "Error: result
    /// (266,927 characters) exceeds maximum allowed tokens. Output has been saved to
    /// <path>.txt. Format: ...".
    fn spilled_result(&self, text: &str) -> Option<String> {
        let t = text.trim_start();
        let path = if t.starts_with("Error: result (") {
            let rest = &t[t.find("has been saved to ")? + "has been saved to ".len()..];
            let end = [".txt", ".json"].iter().filter_map(|x| rest.find(x).map(|i| i + x.len())).min()?;
            &rest[..end]
        } else if t.starts_with("<persisted-output>") {
            // Claude Code's newer note: "Output too large (62.5KB). Full output saved to: <path>".
            let rest = &t[t.find("Full output saved to: ")? + "Full output saved to: ".len()..];
            rest.lines().next()?.trim()
        } else {
            return None;
        };
        (path.starts_with('/') || path.get(1..3) == Some(":\\")).then(|| path.to_owned())
    }

    /// Where Claude Code installs itself.
    fn install_paths(&self) -> Vec<String> {
        strings(&["~/.local/bin/claude", "~/.claude/local/claude", "/opt/homebrew/bin/claude", "/usr/local/bin/claude"])
    }

    fn hosted(&self) -> Option<crate::hosted::Hosted> {
        Some(super::claude_ai::hosted())
    }

    fn hosted_step(&self, op: &crate::hosted::Op, so_far: &[Value], _run_dir: &str) -> Result<crate::hosted::Step, String> {
        super::claude_ai::step(self, op, so_far)
    }

    fn hosted_allow(&self, wanted: &str) -> Option<String> {
        let w = wanted.trim();
        Some(format!("{}:{}", crate::CLAUDE_AI, w.strip_prefix("claude-ai:").unwrap_or(w)))
    }

    fn hosted_guard(&self, name: &str, path: &str, home: &str, text: &str) -> Option<String> {
        super::claude_ai::guard(name, path, home, text)
    }
}

/// The time of day `s` (lowercase) starts with, as Claude Code writes it: "4pm", "4:30pm",
/// "16:00".
pub(crate) fn time_of_day(s: &str) -> Option<(u8, u8)> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let n = digits(s);
    let hour: u8 = s.get(..n)?.parse().ok()?;
    let (minute, rest): (u8, &str) = match s[n..].strip_prefix(':') {
        Some(r) => (r.get(..digits(r))?.parse().ok()?, &r[digits(r)..]),
        None => (0, &s[n..]),
    };
    let rest = rest.trim_start();
    let hour = match (rest.starts_with("am"), rest.starts_with("pm"), hour) {
        (true, _, 12) => 0,
        (true, _, 1..=11) | (_, true, 12) => hour,
        (_, true, 1..=11) => hour + 12,
        (false, false, 0..=23) => hour,
        _ => return None,
    };
    (minute < 60).then_some((hour, minute))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usage_limit_is_told_from_other_failures_with_the_time_it_names() {
        let limit = |e: &str| Claude.usage_limit(e).map(|l| l.resets);
        assert_eq!(limit("You've hit your 5-hour limit · resets 4pm"), Some(Some((16, 0))));
        assert_eq!(limit("You've hit your weekly limit · resets at 4:30am (Asia/Tokyo)"), Some(Some((4, 30))));
        assert_eq!(limit("You've hit your limit · resets 12am"), Some(Some((0, 0))));
        assert_eq!(limit("Claude usage limit reached."), Some(None), "no time named");
        assert_eq!(limit("You've hit your limit · resets 25pm"), Some(None), "a time that is none");
        for other in ["Not logged in · Please run /login", "the agent did not answer in time", "rate limited", ""] {
            assert_eq!(limit(other), None, "{other}");
        }
    }
}
