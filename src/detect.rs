//! `cpt llms`: which LLMs this machine can reach, and the `connections.toml` entries that
//! would let a compartment use them. Kyberion's provider discovery, cut down to what a
//! label needs.
//!
//! Three kinds of evidence, none of which reveals a secret:
//! * agent CLIs on PATH (or where their adapter says they install themselves), by `--version`;
//! * API keys and cloud settings in the environment, by name only, and AWS profiles by
//!   their names in `~/.aws/config`;
//! * LLM servers on this machine (Ollama, LM Studio, llama.cpp), by their model lists on
//!   localhost.
//!
//! `cpt run` starts Claude Code, Codex or Devin, so those are offered under their built-in
//! names (`claude`, `codex`: the compartment's own sign-in), with the backends Claude Code
//! can talk to: Bedrock, Vertex, an API key (through a helper, never in the file) and local
//! servers that speak the Anthropic API. Other agent CLIs are listed for information.

use serde::Serialize;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An agent program (Claude Code, Codex, Gemini CLI...).
    AgentCli,
    /// A key or cloud setting in the environment, or a cloud profile.
    Cloud,
    /// An LLM server on this machine.
    LocalServer,
}

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub name: String,
    pub kind: Kind,
    pub detail: String,
    /// `cpt run` can use it as it is (no more settings needed).
    pub usable_by_cpt_run: bool,
    /// A `connections.toml` entry for it, when one is needed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The name to put in a label's `allow`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_name: Option<String>,
}

/// Run `bin args` with a deadline; its first output line on success.
fn version(bin: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = Command::new(bin).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then(|| out.lines().next().unwrap_or("").trim().to_owned());
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn on_path(program: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path_var?).map(|d| d.join(program)).find(|p| p.is_file())
}

/// Agent CLIs cpt has no adapter for, listed for information: (name, program, version
/// arguments). The built-in adapters name their own programs ([`crate::adapter::Describe::probe`]).
const OTHER_AGENTS: &[(&str, &str, &[&str])] = &[("gemini", "gemini", &["--version"]), ("opencode", "opencode", &["--version"])];

pub fn agents(home: &Path, path_var: Option<&std::ffi::OsStr>) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let builtin = crate::adapter::all().into_iter().map(|a| a.describe()).filter(|d| !d.probe.is_empty()).map(|d| (d.name, d.program, d.probe));
    let others = OTHER_AGENTS.iter().map(|(n, p, a)| ((*n).to_owned(), (*p).to_owned(), a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()));
    for (name, program, args) in builtin.chain(others) {
        let (name, program) = (name.as_str(), program.as_str());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if out.iter().any(|f| f.name == name) {
            continue;
        }
        let mut candidates: Vec<PathBuf> = on_path(program, path_var).into_iter().collect();
        // Where the agent installs itself, as its adapter says (a daemon's PATH is short).
        if let Some(a) = crate::adapter::by_name(name) {
            candidates.extend(crate::adapter::install_paths(a, Some(home)).into_iter().filter(|p| p.is_file()));
        }
        let Some((bin, ver)) = candidates.iter().find_map(|b| version(b, &args, Duration::from_secs(5)).map(|v| (b.clone(), v))) else {
            continue;
        };
        let real = bin.canonicalize().unwrap_or_else(|_| bin.clone());
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        // The agents `cpt run` can start, under their built-in names.
        let builtin = crate::adapter::by_name(name).is_some();
        out.push(Found {
            name: name.to_owned(),
            kind: Kind::AgentCli,
            detail: format!("{} ({})", if ver.is_empty() { "available" } else { &ver }, bin.display()),
            usable_by_cpt_run: builtin,
            connection: None,
            allow_name: builtin.then(|| name.to_owned()),
        });
    }
    out
}

/// The `[profile x]` names of an AWS config file.
pub fn aws_profiles(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let inner = l.strip_prefix('[')?.strip_suffix(']')?.trim();
            match inner.strip_prefix("profile ") {
                Some(p) => Some(p.trim().to_owned()),
                None if inner == "default" => Some("default".to_owned()),
                None => None,
            }
        })
        .collect()
}

fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

pub fn cloud(env: &dyn Fn(&str) -> Option<String>, home: &Path) -> Vec<Found> {
    let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
    let mut out = Vec::new();
    if set("ANTHROPIC_API_KEY") {
        out.push(Found {
            name: "anthropic-api".into(),
            kind: Kind::Cloud,
            detail: "ANTHROPIC_API_KEY is set (value not shown)".into(),
            usable_by_cpt_run: true,
            connection: Some(
                "[anthropic-api]\nkind = \"llm\"\n# keep the key out of this file: store it in the keychain under cpt-anthropic-api\n\
                 settings = { apiKeyHelper = \"security find-generic-password -s cpt-anthropic-api -w\" }\n"
                    .into(),
            ),
            allow_name: Some("anthropic-api".into()),
        });
    }
    if let Ok(text) = std::fs::read_to_string(home.join(".aws/config")) {
        for p in aws_profiles(&text) {
            let name = format!("bedrock-{}", slug(&p));
            out.push(Found {
                name: name.clone(),
                kind: Kind::Cloud,
                detail: format!("AWS profile '{p}' in ~/.aws/config (Bedrock, if the account has it)"),
                usable_by_cpt_run: true,
                connection: Some(format!(
                    "[{name}]\nkind = \"llm\"\nenv = {{ CLAUDE_CODE_USE_BEDROCK = \"1\", AWS_PROFILE = \"{p}\" }}\n"
                )),
                allow_name: Some(name),
            });
        }
    }
    if set("CLAUDE_CODE_USE_VERTEX") || set("ANTHROPIC_VERTEX_PROJECT_ID") {
        let project = env("ANTHROPIC_VERTEX_PROJECT_ID").unwrap_or_else(|| "<project>".into());
        let region = env("CLOUD_ML_REGION").unwrap_or_else(|| "<region>".into());
        out.push(Found {
            name: "vertex".into(),
            kind: Kind::Cloud,
            detail: "Vertex AI settings in the environment".into(),
            usable_by_cpt_run: true,
            connection: Some(format!(
                "[vertex]\nkind = \"llm\"\nenv = {{ CLAUDE_CODE_USE_VERTEX = \"1\", ANTHROPIC_VERTEX_PROJECT_ID = \"{project}\", CLOUD_ML_REGION = \"{region}\" }}\n"
            )),
            allow_name: Some("vertex".into()),
        });
    }
    for (key, what) in [
        ("OPENAI_API_KEY", "OpenAI"),
        ("GEMINI_API_KEY", "Gemini"),
        ("GOOGLE_API_KEY", "Google AI"),
        ("XAI_API_KEY", "xAI Grok"),
        ("OPENROUTER_API_KEY", "OpenRouter"),
    ] {
        if set(key) {
            out.push(Found {
                name: slug(what),
                kind: Kind::Cloud,
                detail: format!(
                    "{key} is set (value not shown); cpt does not take keys from the environment: give cpt's API agent \
                     an llm connection (agent = \"api\") with a key_command for {what}"
                ),
                usable_by_cpt_run: false,
                connection: None,
                allow_name: None,
            });
        }
    }
    out
}

/// `GET path` on localhost:`port`; the body, if the server answers 200 quickly.
fn local_get(port: u16, path: &str) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(s, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    s.take(4 << 20).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    head.lines().next()?.contains(" 200").then(|| body.to_owned())
}

/// Model names from Ollama's `/api/tags` or an OpenAI-style `/v1/models`.
pub fn model_names(body: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let list = v["models"].as_array().or_else(|| v["data"].as_array()).cloned().unwrap_or_default();
    list.iter().filter_map(|m| m["name"].as_str().or_else(|| m["id"].as_str()).map(str::to_owned)).collect()
}

/// Servers to look for: (name, port, model list path, Anthropic-compatible base URL).
const SERVERS: &[(&str, u16, &str)] = &[("ollama", 11434, "/api/tags"), ("lmstudio", 1234, "/v1/models"), ("llamacpp", 8080, "/v1/models")];

pub fn local_servers(get: &dyn Fn(u16, &str) -> Option<String>) -> Vec<Found> {
    let mut out = Vec::new();
    for (server, port, path) in SERVERS {
        let Some(body) = get(*port, path) else { continue };
        let models = model_names(&body);
        if models.is_empty() {
            out.push(Found {
                name: (*server).to_owned(),
                kind: Kind::LocalServer,
                detail: format!("answers on localhost:{port}, no models listed"),
                usable_by_cpt_run: false,
                connection: None,
                allow_name: None,
            });
        }
        for m in models {
            let name = format!("{server}-{}", slug(&m));
            out.push(Found {
                name: name.clone(),
                kind: Kind::LocalServer,
                detail: format!("model '{m}' on localhost:{port} (data stays on this machine; Claude Code needs the server's Anthropic-compatible API)"),
                usable_by_cpt_run: true,
                connection: Some(format!(
                    "[{name}]\nkind = \"llm\"\nenv = {{ ANTHROPIC_BASE_URL = \"http://localhost:{port}\", ANTHROPIC_AUTH_TOKEN = \"{server}\" }}\nmodel = \"{m}\"\nmodels = [\"{m}\"]\n"
                )),
                allow_name: Some(name),
            });
        }
    }
    out
}

/// Everything this machine offers.
pub fn detect(home: &Path) -> Vec<Found> {
    let path_var = std::env::var_os("PATH");
    let mut all = agents(home, path_var.as_deref());
    all.extend(cloud(&|k| std::env::var(k).ok(), home));
    all.extend(local_servers(&local_get));
    all
}
