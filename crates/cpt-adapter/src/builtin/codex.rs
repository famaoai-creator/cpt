//! Codex: its own `CODEX_HOME` per compartment, with cpt's `config.toml` in it: hooks, a
//! permission profile for the sandbox of its commands, the MCP servers the label allows,
//! web search only with `web`. Codex has no file-reading tool of its own: its reads are
//! shell commands, which its sandbox confines. Its hooks fail open, so the sandbox is the
//! wall.

use super::claude;
use crate::{
    path_in, strings, tokens, unix_of_rfc3339, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading, ModelLimit, Reach, Refusals, Rules, Usage,
    UsageSource,
};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Codex;

// Codex models_cache.json (2026-12-15), visibility=list. Use context_window,
// not the optional expanded max_context_window. No output limit is published here.
// The first model in each tier is the default for roles requesting that tier.
// Standard USD per billion tokens (input, output, cached input), 2026-12-15.
// https://developers.openai.com/api/docs/pricing
const CODEX_MODELS: &[(&str, u64, &str, u64, u64, u64)] = &[
    ("gpt-6.3-astra", 272_000, "deep", 8_000, 40_000, 400),
    ("gpt-6.2-sol", 500_000, "balanced", 2_000, 10_000, 100),
    ("gpt-6.2-astra", 272_000, "deep", 8_000, 40_000, 400),
    ("gpt-6.1-terra", 500_000, "balanced", 1_000, 5_000, 50),
    ("gpt-6.1-sol", 500_000, "balanced", 2_000, 10_000, 100),
    ("gpt-6-astra", 272_000, "deep", 10_000, 50_000, 1_000),
    ("gpt-6-sol", 272_000, "balanced", 2_000, 10_000, 200),
    ("gpt-6-luna", 272_000, "fast", 100, 500, 10),
    ("gpt-5.6-luna", 272_000, "fast", 200, 1_200, 20),
];

const RESERVED: &[&str] = &[
    "hooks",
    "permissions",
    "default_permissions",
    "sandbox_mode",
    "sandbox_workspace_write",
    "mcp_servers",
    "web_search",
    "apps",
    "features",
    "projects",
    "profile",
    "profiles",
    "notify",
    "allow_managed_hooks_only",
    "model",
    "model_reasoning_effort",
];

/// Codex's commands (`exec_command` reports as Bash), plans, subagents, questions.
/// The shell: its sandbox holds it (see Reach::Shell).
const SHELL: &[&str] = &["exec_command", "write_stdin"];

const INSIDE: &[&str] = &[
    "update_plan",
    "spawn_agent",
    "send_input",
    "resume_agent",
    "wait_agent",
    "close_agent",
    "request_user_input",
    // Searches the tool list (Codex's deferred tools, its apps among them); calls nothing.
    "tool_search",
];

impl Adapter for Codex {
    fn media_job(&self, output: &str) -> Option<crate::MediaJob> {
        (output == "image").then_some(crate::MediaJob {
            accepts_reference: true,
            reference_args: &["--image", "reference.png", "--"],
            home_var: "CODEX_HOME",
            env: &[],
            auth_sets: &[&[crate::MediaAuthFile { source: "auth.json", target: "auth.json", optional: false }]],
            files: Vec::new(),
            output_dirs: &["generated_images"],
            tool: "image_generation",
            args: &[
                "exec",
                "--ephemeral",
                "--ignore-user-config",
                "--ignore-rules",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--disable",
                "shell_tool",
                "--disable",
                "apps",
                "--disable",
                "plugins",
                "--disable",
                "multi_agent",
                "--disable",
                "multi_agent_v2",
                "--enable",
                "image_generation",
                "-c",
                "web_search=\"disabled\"",
                "--json",
                "{reference}",
                "-",
            ],
        })
    }

    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: false,
            name: "codex".into(),
            display: "Codex".into(),
            home_suffix: ".codex".into(),
            program: "codex".into(),
            program_var: "CPT_CODEX".into(),
            reserved_settings: strings(RESERVED),
            refusals: Refusals {
                // Codex's app-server takes orders a session does not pass through: it reads
                // and writes files, runs commands and rewrites its config for whoever is
                // connected, and it runs cpt's hooks only once its client trusts them. Only
                // cpt ask, which uses threads and turns alone and trusts exactly cpt's
                // hooks, may be its client.
                ask_only: strings(&["app-server"]),
                subcommands: strings(&["sandbox", "cloud", "remote-control", "exec-server", "app", "apply", "update", "debug"]),
                flags: strings(&[
                    "-c",
                    "--config",
                    "--enable",
                    "--disable",
                    "-p",
                    "--profile",
                    "-s",
                    "--sandbox",
                    "--dangerously-bypass-approvals-and-sandbox",
                    "--full-auto",
                    "-C",
                    "--cd",
                    "--add-dir",
                    "--worktree",
                    "--search",
                    "--remote",
                    "--remote-auth-token-env",
                    "--oss",
                    "--local-provider",
                    "--ignore-user-config",
                    "-m",
                    "--model",
                ]),
                why: "cpt sets it from the compartment's rules, or it would leave them (another config, sandbox or \
                      profile, features off, more folders, web search, a remote or local model, cloud tasks; the \
                      app-server gives its client ways around the compartment: use cpt ask); choose a model with \
                      cpt run --model / --effort"
                    .into(),
                ..Refusals::default()
            },
            cwd_env: None,
            efforts: strings(&["minimal", "low", "medium", "high", "xhigh"]),
            protected: crate::strings(&["config.toml", "managed_config.toml", "rules/"]),
            // `CODEX_HOME/skills`: the person's skills.
            skills: crate::strings(&["skills/"]),
            shell_mediated: false,
            probe: strings(&["--version"]),
            own_env: strings(&["CODEX_"]),
            headless: strings(&["exec", "--skip-git-repo-check", "{prompt}"]),
            credentials: strings(&["OPENAI_", "AZURE_OPENAI"]),
            sign_in: true,
            account_commands: strings(&["login", "logout"]),
            usage: vec![UsageSource { glob: "sessions/**/*.jsonl".into(), sqlite: None }],
            // Its sessions' records and its prompt history; its sign-in is auth.json.
            memory: strings(&["sessions/", "history.jsonl"]),
            home_private: strings(&[".codex/"]),
            // What the agent was seen to load at its start, by a probe (2026-12-10: a
            // codeword in each candidate file, the agent asked for the codewords it was given).
            instructions: strings(&["AGENTS.md", "AGENTS.override.md", ".agents/skills"]),
            model_limits: CODEX_MODELS
                .iter()
                .map(|&(model, context, tier, prompt, completion, cache_read)| ModelLimit {
                    price: Some(crate::pricing::ListPrice {
                        prompt,
                        completion,
                        cache_read,
                        cache_write: prompt * 5 / 4, // Standard 30-minute write.
                        cache_write_1h: None,
                        long_context_from: Some(272_001),
                        long_scale_halves: None,
                    }),
                    model: model.into(),
                    context,
                    output: None,
                    tier: Some(tier.into()),
                })
                .collect(),
            // cpt's servers are in the config.toml cpt writes; nothing else is loaded.
            mcp: Some(McpLoading::default()),
            endpoint_setting: None,
        }
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        let notes = vec![
            if r.chatgpt {
                "apps:       Codex apps (the ChatGPT sign-in's connectors) on; each call checked by the hook (chatgpt:<app>)"
            } else {
                "apps:       Codex apps (connectors) off"
            }
            .to_owned(),
            format!("web:        {}", if r.web { "Codex web search" } else { "closed" }),
            "tools:      shell (sandboxed), apply_patch, cpt, allowed connectors; any other tool is refused".to_owned(),
        ];
        // The hook runs in a shell Codex starts; the session's identity goes on its command line.
        if let Some((k, _)) = r.hook_env.iter().find(|(_, v)| v.contains('\'')) {
            return Err(format!("{k} contains a single quote"));
        }
        let prefix: String = r.hook_env.iter().map(|(k, v)| format!("{k}='{v}' ")).collect();
        let hook = format!("{prefix}{}", r.hook_command);
        // Codex's own folder holds its sign-in: Codex reads it, its commands do not.
        let readable: Vec<String> = r.reopened.iter().filter(|p| !r.agent_home_forms.iter().any(|h| Path::new(p.as_str()).starts_with(h))).cloned().collect();
        let mut config = config(&hook, r, &readable)?;
        // The model and effort the person chose.
        let mut chosen = toml::Table::new();
        if let Some(m) = &r.model {
            chosen.insert("model".into(), m.clone().into());
        }
        if let Some(e) = &r.effort {
            chosen.insert("model_reasoning_effort".into(), e.clone().into());
        }
        if !chosen.is_empty() {
            let mut t: toml::Table = toml::from_str(&config).map_err(|e| e.to_string())?;
            t.extend(chosen);
            config = toml::to_string(&t).map_err(|e| format!("cannot write Codex config: {e}"))?;
        }
        let files = vec![(format!("{}/config.toml", r.agent_home), config)];
        // cpt writes these hooks itself, so they need no review in Codex; `--strict-config`
        // stops a Codex that would not understand them.
        let args = vec!["--dangerously-bypass-hook-trust".to_owned(), "--strict-config".to_owned()];
        let env = vec![("CODEX_HOME".to_owned(), r.agent_home.clone())];
        Ok(Launch { files, env, args, notes, settings: Value::Null, mcp: Value::Null })
    }

    fn classify(&self, tool: &str, ti: &Value, cwd: &Path) -> Result<Reach, String> {
        Ok(match tool {
            // A patch names the files it adds, changes, deletes and moves to.
            "apply_patch" => {
                let patch = ["command", "patch", "input"].iter().find_map(|k| ti[*k].as_str()).or_else(|| ti.as_str()).ok_or("apply_patch without a patch")?;
                let files = patch_files(patch);
                if files.is_empty() {
                    return Err("apply_patch names no file".into());
                }
                Reach::Files(files.into_iter().map(|f| (Access::Write, f)).collect())
            }
            "view_image" => Reach::Files(vec![(Access::Read, path_in(ti, &["path"]).ok_or("view_image without path")?)]),
            // MCP resources, by server.
            "list_mcp_resources" | "list_mcp_resource_templates" | "read_mcp_resource" => match ti["server"].as_str() {
                Some("cpt") => Reach::Inside,
                other => Reach::McpServer(other.map(str::to_owned)),
            },
            t if SHELL.contains(&t) => Reach::Shell,
            t if INSIDE.contains(&t) => Reach::Inside,
            // Codex's apps, one server for all: the hook sees `mcp__codex_apps__<app>__<tool>`
            // (gmail__list_labels), the model `..__<app>_<tool>`; the connection is the app
            // where it can be told apart, else the whole name (label::covers matches its prefix).
            t if t.starts_with("mcp__codex_apps__") => {
                let rest = &t["mcp__codex_apps__".len()..];
                let app = rest.split_once("__").map_or(rest, |(app, _)| app);
                Reach::Connection(format!("{}:{app}", crate::CHATGPT))
            }
            // Codex reports its shell as `Bash` and MCP tools as `mcp__<server>__<tool>`.
            _ => claude::Claude.classify(tool, ti, cwd)?,
        })
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        claude::Claude.render(deny)
    }

    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        // The thread to resume goes in `thread/resume`, not on the command line.
        Some((vec!["app-server".to_owned()], AskProtocol::CodexAppServer))
    }

    /// A rollout file is one conversation: `turn_context` names the model, and a
    /// `token_count` event the last call (`last_token_usage`) and the running total. The
    /// same event comes again with the same total: a call is counted when the total moves.
    /// Cached input and cache writes are counted within the input; reasoning within the
    /// output.
    fn generated_skill_dir(&self) -> Option<&'static str> {
        Some(".system")
    }

    fn explain_failure(&self, error: &str) -> Option<String> {
        let e = error.to_ascii_lowercase();
        (e.contains("401 unauthorized") || e.contains("not logged in") || e.contains("refresh_token_expired")).then(||
            "Codex authentication failed. In the compartment folder run `cpt run --print --llm codex` (use your connection name). Find CODEX_HOME in env. Replace <path> with that exact directory in `CODEX_HOME='<path>' codex login status` and `CODEX_HOME='<path>' codex login`. Do not copy credentials.".to_owned())
    }

    fn usage(&self, _source: usize, file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        let mut conversation =
            file.rsplit('/').next().and_then(|n| n.strip_suffix(".jsonl")).and_then(|n| n.get(n.len().saturating_sub(36)..)).map(str::to_owned);
        let (mut model, mut out, mut seen) = (None, Vec::new(), Value::Null);
        for l in records {
            let Ok(v) = serde_json::from_str::<Value>(l) else { continue };
            let p = &v["payload"];
            match (v["type"].as_str(), p["type"].as_str()) {
                (Some("session_meta"), _) => conversation = p["id"].as_str().map(str::to_owned).or(conversation),
                (Some("turn_context"), _) => model = p["model"].as_str().map(str::to_owned),
                (_, Some("token_count")) => {
                    let total = &p["info"]["total_token_usage"];
                    let u = &p["info"]["last_token_usage"];
                    if !u.is_object() || *total == seen {
                        continue;
                    }
                    seen = total.clone();
                    let (read, written) = (tokens(&u["cached_input_tokens"]), tokens(&u["cache_write_input_tokens"]));
                    out.push(Usage {
                        conversation: conversation.clone(),
                        // The running total names the call.
                        id: Some(format!("{}", tokens(&total["total_tokens"]))),
                        time: v["timestamp"].as_str().and_then(unix_of_rfc3339),
                        model: model.clone(),
                        input: tokens(&u["input_tokens"]).saturating_sub(read + written),
                        output: tokens(&u["output_tokens"]),
                        cache_read: read,
                        cache_write: written,
                        ..Usage::default()
                    });
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn hosted(&self) -> Option<crate::hosted::Hosted> {
        Some(super::chatgpt::hosted())
    }

    fn hosted_step(&self, op: &crate::hosted::Op, so_far: &[Value], run_dir: &str) -> Result<crate::hosted::Step, String> {
        super::chatgpt::step(op, so_far, run_dir)
    }

    /// Codex names an app's tools by its slug, and so does a label.
    fn hosted_allow(&self, wanted: &str) -> Option<String> {
        let w = wanted.trim();
        Some(format!("{}:{}", crate::CHATGPT, super::chatgpt::slug(w.strip_prefix("chatgpt:").unwrap_or(w))))
    }

    fn hosted_guard(&self, name: &str, path: &str, home: &str, text: &str) -> Option<String> {
        super::chatgpt::guard(name, path, home, text)
    }
}

/// The files a Codex patch touches, as written in it (relative to the working directory,
/// or absolute).
pub fn patch_files(patch: &str) -> Vec<PathBuf> {
    const MARKS: &[&str] = &["*** Add File: ", "*** Update File: ", "*** Delete File: ", "*** Move to: "];
    patch.lines().filter_map(|l| MARKS.iter().find_map(|m| l.strip_prefix(m))).map(|p| PathBuf::from(p.trim())).filter(|p| !p.as_os_str().is_empty()).collect()
}

fn toml_of(v: &Value) -> Result<toml::Value, String> {
    toml::Value::try_from(v).map_err(|e| format!("cannot express {v} in TOML: {e}"))
}

/// Codex's `config.toml` for a session: the cpt hook on every tool, a permission profile
/// that holds the same filesystem rules as Claude Code's sandbox (more specific paths win,
/// so the compartment's folder is writable inside a closed tree, its fixed areas read
/// only), the network only for the label's hosts (through Codex's proxy), web search only
/// with `web`, Codex apps only with `chatgpt` (each call judged by the hook), no Codex memories (cpt cannot see what they carry), and
/// the MCP servers the label allows. The LLM contract's settings come first; the keys cpt
/// owns cannot be set there (see `connect`).
fn config(hook: &str, r: &Rules, readable: &[String]) -> Result<String, String> {
    let mut t = match toml_of(&Value::Object(r.llm_settings.clone()))? {
        toml::Value::Table(t) => t,
        _ => toml::Table::new(),
    };
    let handler = |timeout: u32| json!([{ "type": "command", "command": hook, "timeout": timeout }]);
    let hooks = json!({
        "SessionStart": [{ "hooks": handler(30) }],
        // Codex allows a SessionEnd hook three seconds at most.
        "SessionEnd": [{ "hooks": handler(3) }],
        "PreToolUse": [{ "matcher": "*", "hooks": handler(30) }],
        "PostToolUse": [{ "matcher": "Bash", "hooks": handler(30) }],
        // cpt wrote these hooks: no review in Codex. The command-line flag does this for
        // the TUI and `exec`; `app-server` reads only this.
        "bypass_hook_trust": true,
    });
    let mut fs_map = Map::new();
    for p in readable {
        fs_map.insert(p.clone(), json!("read"));
    }
    fs_map.insert(r.dir.clone(), json!("write"));
    for p in &r.read_only {
        fs_map.insert(p.clone(), json!("read"));
    }
    // Last, so that a closed place listed twice stays closed.
    for p in &r.closed {
        fs_map.insert(p.clone(), json!("deny"));
    }
    fs_map.insert(r.dir.clone(), json!("write"));
    let domains: Map<String, Value> = r.hosts.iter().map(|h| (h.clone(), json!("allow"))).collect();
    let mut network = json!({ "enabled": !r.hosts.is_empty() });
    if !domains.is_empty() {
        network["domains"] = Value::Object(domains);
    }
    let mut mcp = Map::new();
    for (name, def) in &r.servers {
        let mut d = def.clone();
        if let Value::Object(m) = &mut d {
            m.remove("type");
            // Codex calls a remote server's headers `http_headers`.
            if let Some(h) = m.remove("headers") {
                m.insert("http_headers".into(), h);
            }
            // cpt's tools check the compartment and record every call themselves; other
            // connectors keep Codex's approval prompt.
            if name == "cpt" {
                m.insert("default_tools_approval_mode".into(), json!("approve"));
                // claude_ai_call runs the compartment's Claude: longer than Codex's 60 s.
                m.insert("tool_timeout_sec".into(), json!(200));
            }
        }
        mcp.insert(name.clone(), d);
    }
    let mut ours = json!({
        "default_permissions": "cpt",
        "web_search": if r.web { "live" } else { "disabled" },
        "features": { "hooks": true, "network_proxy": true, "apps": r.chatgpt, "memories": false },
        "hooks": hooks,
        "permissions": { "cpt": {
            "description": "cpt compartment",
            "extends": ":workspace",
            "filesystem": fs_map,
            "network": network,
        } },
        "mcp_servers": mcp,
    });
    if r.no_subagents {
        ours["features"]["multi_agent"] = json!(false);
        ours["features"]["multi_agent_v2"] = json!(false);
    }
    if r.no_shell {
        ours["features"]["shell_tool"] = json!(false);
    }
    if let toml::Value::Table(o) = toml_of(&ours)? {
        t.extend(o);
    }
    toml::to_string(&t).map_err(|e| format!("cannot write Codex config: {e}"))
}

#[cfg(test)]
mod sign_in_tests {
    use super::*;
    #[test]
    fn action_for_missing_sign_in_does_not_echo_provider_details() {
        let why = Codex.explain_failure("unexpected status 401 Unauthorized: Missing bearer or basic authentication: private").unwrap();
        assert!(why.contains("CODEX_HOME") && why.contains("codex login status") && !why.contains("private"));
        assert!(Codex.explain_failure("model unavailable").is_none());
    }
}
