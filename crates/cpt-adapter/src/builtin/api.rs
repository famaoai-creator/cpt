//! An LLM reached through its API, with cpt's own agent (`cpt agent`) as the agent
//! program. The agent is small: it calls the API, offers the model a few file tools and the
//! MCP servers of the compartment (cpt's among them), and runs cpt's hook before every tool
//! call, like any other agent. It has no shell and starts no subagents, so nothing it does
//! is out of the hook's sight; and it fails closed: a hook that cannot run refuses the call.
//!
//! The connection says which API and how to reach it:
//!
//! ```toml
//! [b-anthropic]
//! kind = "llm"
//! agent = "api"
//! model = "claude-opus-5-5"
//! settings = { protocol = "anthropic", key_command = ["security", "find-generic-password", "-s", "cpt-b-anthropic", "-w"] }
//!
//! [b-local]
//! kind = "llm"
//! agent = "api"
//! model = "qwen3:8b"
//! settings = { protocol = "openai", url = "http://localhost:11434/v1" }
//! ```
//!
//! * `protocol`: `anthropic` (the Messages API) or `openai` (Chat Completions, which most
//!   other APIs and local servers also speak).
//! * `url`: the API's base (default: Anthropic's or OpenAI's).
//! * `key_secret`: the name of a secret of the session's compartment (`cpt secret set <compartment>
//!   <name>`), read by cpt from the OS's credential store: each compartment its own key.
//! * `key_command`: a program and its arguments that print the key (a keychain, `ant auth
//!   print-credentials --access-token`); the key is never written to a file. None of the
//!   two: no key.
//! * `auth`: `x-api-key` (Anthropic's default) or `bearer` (OpenAI's).
//! * `headers`, `body`: more headers and request fields, as given (cpt's fields win).
//! * `file_tools_only`: omit MCP and WebFetch for small models (default false).
//! * `max_tokens`: the reply's limit (Anthropic's requests need one; default 16000).

use crate::{strings, Access, Adapter, AskProtocol, Describe, HookOut, Launch, McpLoading, Reach, Rules, Usage, UsageSource};
use serde_json::{json, Map, Value};
use std::path::Path;

#[derive(Debug)]
pub struct Api;

/// The agent's settings file, in its folder.
pub const CONFIG_FILE: &str = "agent.json";
/// Where the agent keeps conversations, and what each used (one [`Usage`] per line).
pub const CONVERSATIONS: &str = "conversations";

/// Where cpt places the session's skills, in the agent's folder; `cpt agent` reads them there.
pub const SKILLS: &str = "skills/";
/// Settings cpt writes.
const RESERVED: &[&str] = &["hooks", "hook", "servers", "dir", "home", "model", "effort", "tools", "system", "messages"];
use crate::llm_api::PROTOCOLS;

impl Adapter for Api {
    fn describe(&self) -> Describe {
        Describe {
            can_disable_subagents: true,
            explicit_effort_only: true,
            name: "api".into(),
            display: "API".into(),
            home_suffix: ".api".into(),
            // cpt itself (`cpt agent`).
            program: "cpt".into(),
            program_var: "CPT_API_AGENT".into(),
            reserved_settings: strings(RESERVED),
            refusals: crate::Refusals {
                subcommands: Vec::new(),
                flags: strings(&["--config"]),
                ask_only: strings(&["acp"]),
                project_files: Vec::new(),
                why: "cpt writes the agent's settings from the compartment's rules".into(),
            },
            cwd_env: None,
            efforts: strings(&["none", "minimal", "low", "medium", "high", "xhigh", "max"]),
            protected: crate::strings(&["agent.json"]),
            skills: vec![SKILLS.into()],
            shell_mediated: false,
            probe: Vec::new(),
            own_env: Vec::new(),
            headless: Vec::new(),
            credentials: strings(&["GEMINI_", "GOOGLE_API_KEY", "XAI_", "OPENROUTER_"]),
            sign_in: false,
            account_commands: Vec::new(),
            usage: vec![UsageSource { glob: format!("{CONVERSATIONS}/*.usage.jsonl"), sqlite: None }],
            // cpt's own agent loads no instruction files.
            instructions: Vec::new(),
            model_limits: Vec::new(),
            // It starts the servers cpt gives it and no others.
            mcp: Some(McpLoading::default()),
            // Where its calls go: a server on this machine is not priced.
            memory: Vec::new(),
            home_private: Vec::new(),
            endpoint_setting: Some("url".into()),
        }
    }

    fn launch(&self, r: &Rules) -> Result<Launch, String> {
        let s = &r.llm_settings;
        let protocol = s.get("protocol").and_then(Value::as_str).ok_or("an API LLM names its protocol in settings: anthropic or openai")?;
        if !PROTOCOLS.contains(&protocol) {
            return Err(format!("protocol '{protocol}': use anthropic or openai"));
        }
        let url = match s.get("url") {
            // The one check that generation also makes (`crate::endpoint`): a host is read whole,
            // so `http://localhost.example` is not this machine.
            Some(Value::String(u)) => match crate::endpoint::api_base(u) {
                Ok(()) => u.trim_end_matches('/').to_owned(),
                Err(why) => return Err(format!("url {u:?}: {why}")),
            },
            Some(u) => return Err(format!("url {u}: {}", crate::endpoint::REFUSED)),
            None if protocol == "anthropic" => "https://api.anthropic.com".to_owned(),
            None => "https://api.openai.com/v1".to_owned(),
        };
        let model = r.model.clone().ok_or("an API LLM needs a model: set model in the connection, or cpt run --model")?;
        let key_command: Vec<String> = match s.get("key_command") {
            None => Vec::new(),
            Some(Value::Array(a)) if !a.is_empty() && a.iter().all(Value::is_string) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            Some(_) => return Err("key_command is a program and its arguments: a list of strings".into()),
        };
        let key_secret = match s.get("key_secret") {
            None => None,
            // cpt checks the name as it checks every secret's (`cpt_client::name`) before the
            // session starts; here it is only told from a value that is no name at all (a path,
            // a key pasted in its place).
            Some(Value::String(n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) => Some(n.clone()),
            Some(_) => return Err("key_secret is the name of a secret".into()),
        };
        if key_secret.is_some() && !key_command.is_empty() {
            return Err("give key_secret or key_command, not both".into());
        }
        let auth = match s.get("auth").and_then(Value::as_str) {
            Some(a @ ("x-api-key" | "bearer")) => a.to_owned(),
            Some(a) => return Err(format!("auth '{a}': use x-api-key or bearer")),
            None if protocol == "anthropic" => "x-api-key".into(),
            None => "bearer".into(),
        };
        let obj = |k: &str| -> Result<Map<String, Value>, String> {
            match s.get(k) {
                None => Ok(Map::new()),
                Some(Value::Object(m)) => Ok(m.clone()),
                Some(_) => Err(format!("{k} is a table")),
            }
        };
        let headers = obj("headers")?;
        if headers.values().any(|v| !v.is_string()) {
            return Err("headers are strings".into());
        }
        if let Some(k) = headers.keys().find(|k| ["authorization", "x-api-key"].contains(&k.to_ascii_lowercase().as_str())) {
            return Err(format!("header {k}: the key comes from key_secret or key_command, never from a file"));
        }
        let files_only = match s.get("file_tools_only") {
            None => false,
            Some(v) => v.as_bool().ok_or("file_tools_only must be a boolean")?,
        };
        let empty = Map::new();
        let servers = if files_only { &empty } else { &r.servers };
        let web = r.web && !files_only;
        let max_tokens = match s.get("max_tokens") {
            None => 16_000,
            Some(v) => v.as_u64().filter(|n| *n > 0).ok_or("max_tokens is a positive number")?,
        };
        if let Some((k, _)) = r.hook_env.iter().find(|(_, v)| v.contains('\'')) {
            return Err(format!("{k} contains a single quote"));
        }
        let prefix: String = r.hook_env.iter().map(|(k, v)| format!("{k}='{v}' ")).collect();
        let config = json!({
            "protocol": protocol,
            "url": url,
            "model": model,
            "effort": r.effort,
            "max_tokens": max_tokens,
            "key_command": key_command,
            "key_secret": key_secret,
            "compartment": r.compartment,
            "auth": auth,
            "headers": headers,
            "body": obj("body")?,
            "hook": format!("{prefix}{}", r.hook_command),
            "servers": servers,
            "dir": r.dir,
            "home": r.agent_home,
            "web": web,
        });
        let path = format!("{}/{CONFIG_FILE}", r.agent_home);
        let mut notes = vec![
            format!("api:        {protocol} at {url}, model {model}"),
            format!(
                "key:        {}",
                match (&key_secret, key_command.first()) {
                    (Some(n), _) => format!("secret {n} of {} (the OS's credential store)", r.compartment),
                    (None, Some(p)) => format!("from {p}"),
                    (None, None) => "none".to_owned(),
                }
            ),
            if files_only {
                "tools:      Read, Write, Edit, List, Grep through cpt's hook; no MCP or shell".to_owned()
            } else {
                "tools:      Read, Write, Edit, List, Grep and the MCP servers, each through cpt's hook; no shell".to_owned()
            },
        ];
        notes.push(format!("web:        {}", if web { "WebFetch (public addresses; each fetch through the hook)" } else { "closed" }));
        let mut shown = config.clone();
        shown["hook"] = json!(r.hook_command);
        Ok(Launch {
            files: vec![(path.clone(), crate::pretty(&config))],
            env: Vec::new(),
            args: vec!["agent".into(), "--config".into(), path],
            notes,
            settings: shown,
            mcp: json!({ "mcpServers": servers }),
        })
    }

    fn classify(&self, tool: &str, a: &Value, cwd: &Path) -> Result<Reach, String> {
        let path = |k: &str| crate::path_in(a, &[k]);
        Ok(match tool {
            "Read" => Reach::Files(vec![(Access::Read, path("file_path").ok_or("Read without a file_path")?)]),
            "Write" | "Edit" => Reach::Files(vec![(Access::Write, path("file_path").ok_or_else(|| format!("{tool} without a file_path"))?)]),
            "List" | "Grep" => Reach::Files(vec![(Access::Read, path("path").unwrap_or_else(|| cwd.to_path_buf()))]),
            "WebFetch" => Reach::Connection(crate::WEB.into()),
            t => match crate::mcp_server_of(t) {
                Some("cpt") => Reach::Inside,
                Some(s) if !s.is_empty() => Reach::Connection(s.into()),
                _ => Reach::Unknown,
            },
        })
    }

    fn render(&self, deny: Option<&str>) -> HookOut {
        HookOut { stdout: deny.map(crate::claude_deny), stderr: None, exit: 0 }
    }

    /// Keys of the APIs this agent speaks, found in the environment: cpt does not take
    /// them from there, so they are listed for information.
    fn detect(&self) -> Vec<crate::detect::Sign> {
        [
            ("OPENAI_API_KEY", "OpenAI"),
            ("GEMINI_API_KEY", "Gemini"),
            ("GOOGLE_API_KEY", "Google AI"),
            ("XAI_API_KEY", "xAI Grok"),
            ("OPENROUTER_API_KEY", "OpenRouter"),
        ]
        .into_iter()
        .map(|(key, what)| crate::detect::Sign::Env {
            name: crate::detect::slug(what),
            any: vec![key.into()],
            detail: format!(
                "{key} is set (value not shown); cpt does not take keys from the environment: give cpt's API agent \
                     an llm connection (agent = \"api\") with a key_command for {what}"
            ),
            connection: None,
        })
        .collect()
    }

    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        Some((strings(&["acp"]), AskProtocol::Acp))
    }

    /// One [`Usage`] per line, as the agent wrote it from the API's answer.
    fn usage(&self, _source: usize, _file: &str, records: &[String]) -> Result<Vec<Usage>, String> {
        Ok(records.iter().filter_map(|l| serde_json::from_str::<Usage>(l).ok()).collect())
    }
}
