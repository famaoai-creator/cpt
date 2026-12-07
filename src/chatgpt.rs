//! A compartment's ChatGPT connectors (Codex's apps) used from cpt: listed, read and called
//! through Codex's app-server with the compartment's own Codex sign-in, with no model in
//! between.
//!
//! * `app/installed`, then `app/read`: the apps of the sign-in, by name (`app/list` would
//!   page through the whole app directory). OpenAI's own (`connector_openai_*`: plugin
//!   management, safety settings, ...) are marked, so a person sees what is the compartment's.
//! * `app/read` with `includeTools`: an app's tools, each marked `isReadOnly` by OpenAI.
//! * `mcpServer/tool/call` (server `codex_apps`, tool `<app>.<tool>`): one call, the tool's
//!   own answer. It needs a thread; an ephemeral one is started, and no turn is run.
//!
//! The app-server is started in an empty folder with the compartment's `CODEX_HOME`, apps on,
//! no MCP servers and no hooks of its config, and without the environment's LLM settings.
//! Only tools OpenAI marks read-only are called this way: a call through cpt has no person
//! to approve it ([`crate::mcp`] checks the label and records each call).

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long one use of the app-server may take in all (Codex gives cpt's tools 200 s).
pub const LIMIT: Duration = Duration::from_secs(150);

/// An app as listed.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct App {
    pub id: String,
    pub name: String,
    /// The name its tools carry (`gmail`, `google_drive`), and what a label allows:
    /// `chatgpt:<slug>`.
    pub slug: String,
    pub accessible: bool,
    pub enabled: bool,
    /// One of OpenAI's own apps (`connector_openai_*`), not a connection of the compartment's.
    pub openai: bool,
}

/// One tool of an app.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Tool {
    pub name: String,
    pub read_only: bool,
    pub description: String,
}

/// The name Codex gives an app's tools: its name in lower case, other characters `_`.
pub fn slug(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    s.trim_matches('_').to_owned()
}

/// The apps in an `app/list` result.
pub fn parse_apps(result: &Value) -> Vec<App> {
    result["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let name = a["name"].as_str()?.to_owned();
            Some(App {
                id: a["id"].as_str()?.to_owned(),
                slug: slug(&name),
                name,
                accessible: a["isAccessible"] == true,
                enabled: a["isEnabled"] != false,
                openai: a["id"].as_str().is_some_and(|i| i.starts_with("connector_openai_")),
            })
        })
        .collect()
}

fn installed_ids(installed: &Value) -> Vec<String> {
    installed["apps"].as_array().into_iter().flatten().filter_map(|a| a["id"].as_str().map(str::to_owned)).collect()
}

/// The apps of an `app/installed` result, named from `app/read`'s.
pub fn parse_installed(installed: &Value, read: &Value) -> Vec<App> {
    installed["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let id = a["id"].as_str()?.to_owned();
            let named = read["apps"].as_array().into_iter().flatten().find(|r| r["id"] == id.as_str());
            let name = named.and_then(|r| r["name"].as_str()).or(a["runtimeName"].as_str())?.to_owned();
            Some(App {
                slug: slug(&name),
                openai: id.starts_with("connector_openai_"),
                id,
                name,
                accessible: a["callable"] == true,
                enabled: a["enabled"] != false,
            })
        })
        .collect()
}

/// The tools in an `app/read` result.
pub fn parse_tools(result: &Value) -> Vec<Tool> {
    let app = &result["apps"][0];
    let list = app["toolSummaries"].as_array().or_else(|| app["metadata"]["toolSummaries"].as_array());
    list.into_iter()
        .flatten()
        .filter_map(|t| {
            Some(Tool {
                name: t["name"].as_str()?.to_owned(),
                read_only: t["isReadOnly"] == true,
                description: t["description"].as_str().unwrap_or_default().chars().take(300).collect(),
            })
        })
        .collect()
}

/// The text of a tool's answer: its `content` text, and its `structuredContent` (where
/// apps put the data; the text is often only "Action completed.").
pub fn text_of(result: &Value) -> String {
    let texts: Vec<&str> = result["content"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect();
    let mut out = texts.join("\n");
    match &result["structuredContent"] {
        Value::Null => {
            if texts.is_empty() {
                out = result["content"].to_string();
            }
        }
        v => {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&serde_json::to_string_pretty(v).unwrap_or_default());
        }
    }
    out
}

/// A running app-server of one compartment's Codex sign-in.
pub struct Server {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    next: u64,
    empty: PathBuf,
    until: Instant,
}

impl Server {
    /// Start `codex app-server` with `codex_home` (the compartment's `CODEX_HOME`).
    pub fn start(codex: &Path, codex_home: &Path, compartment: &crate::CompartmentId) -> Result<Self, String> {
        if !codex_home.join("auth.json").exists() {
            return Err(format!(
                "'{compartment}' has not signed in to Codex here: a person adds 'codex' to its label's allow if needed, runs cpt run --llm codex in it and signs in"
            ));
        }
        let empty = crate::platform::fresh_private_dir("cpt-chatgpt").map_err(|e| format!("cannot make a temp folder: {e}"))?;
        let mut c = Command::new(codex);
        c.args(["app-server", "-c", "features.apps=true", "-c", "features.hooks=false", "-c", "mcp_servers={}"]);
        c.current_dir(&empty).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        for (k, _) in std::env::vars() {
            if crate::run::INHERITED_PREFIXES.iter().any(|p| k.starts_with(p)) {
                c.env_remove(&k);
            }
        }
        c.env("CODEX_HOME", codex_home);
        crate::platform::isolate(&mut c);
        let mut child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&empty);
                return Err(format!("cannot start codex: {e}"));
            }
        };
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let mut s = Server { child, stdin, lines, next: 0, empty, until: Instant::now() + LIMIT };
        s.call("initialize", json!({ "clientInfo": { "name": "cpt", "version": env!("CARGO_PKG_VERSION") } }))?;
        s.notify("initialized")?;
        Ok(s)
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        writeln!(self.stdin, "{}", json!({ "method": method })).map_err(|e| e.to_string())
    }

    /// One request; its result, or its error as text.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        writeln!(self.stdin, "{}", json!({ "id": id, "method": method, "params": params })).map_err(|e| format!("codex app-server: {e}"))?;
        loop {
            let left = self.until.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|_| format!("codex app-server did not answer {method} in time"))?;
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            // A request of the server's (an approval, a question): nobody is here to answer it.
            if m.get("method").is_some() && m.get("id").is_some() {
                let no = json!({ "id": m["id"], "error": { "code": -32601, "message": "cpt answers no requests" } });
                writeln!(self.stdin, "{no}").map_err(|e| format!("codex app-server: {e}"))?;
                continue;
            }
            if m["id"] != id {
                continue;
            }
            if let Some(e) = m.get("error") {
                return Err(format!("{method}: {}", e["message"].as_str().unwrap_or("failed")));
            }
            return Ok(m["result"].clone());
        }
    }

    /// The apps installed for the sign-in.
    pub fn apps(&mut self) -> Result<Vec<App>, String> {
        let installed = self.call("app/installed", json!({}))?;
        Ok(parse_installed(&installed, &self.call("app/read", json!({ "appIds": installed_ids(&installed) }))?))
    }

    /// The app named `connector` (its name, slug or id), among the accessible ones.
    pub fn app(&mut self, connector: &str) -> Result<App, String> {
        let want = crate::label::connector_key(connector.strip_prefix("chatgpt:").unwrap_or(connector));
        let apps: Vec<App> = self.apps()?.into_iter().filter(|a| a.accessible).collect();
        let names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
        apps.into_iter()
            .find(|a| crate::label::connector_key(&a.name) == want || crate::label::connector_key(&a.slug) == want || a.id == connector)
            .ok_or_else(|| format!("'{connector}' is not a connected app of this compartment's ChatGPT sign-in (it has: {})", names.join(", ")))
    }

    /// The tools of `app`.
    pub fn tools(&mut self, app: &App) -> Result<Vec<Tool>, String> {
        Ok(parse_tools(&self.call("app/read", json!({ "appIds": [app.id], "includeTools": true }))?))
    }

    /// Call `tool` of `app` once with `args`: its answer (`content`, `isError`, ...).
    pub fn call_tool(&mut self, app: &App, tool: &str, args: &Value) -> Result<Value, String> {
        let thread = self.call("thread/start", json!({ "cwd": self.empty, "approvalPolicy": "never", "ephemeral": true }))?;
        let id = thread["thread"]["id"].as_str().ok_or("codex started no thread")?.to_owned();
        self.call("mcpServer/tool/call", json!({ "threadId": id, "server": "codex_apps", "tool": format!("{}.{tool}", app.slug), "arguments": args }))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        crate::platform::stop(self.child.id(), crate::platform::Stop::Tree);
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.empty);
    }
}

/// The compartment's Codex folder (`CODEX_HOME`) under cpt's state.
pub fn codex_home(state_dir: &Path, compartment: &crate::CompartmentId) -> PathBuf {
    state_dir.join("agents").join(format!("{compartment}.codex"))
}
