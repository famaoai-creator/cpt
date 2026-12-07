//! cpt's own agent (`cpt agent`), for LLMs reached through their API (the `api` adapter).
//!
//! `cpt run` starts it like any agent program, with the settings the adapter wrote. It
//! keeps the agent small enough that nothing it does escapes the hook:
//! * tools: Read, Write, Edit, List and Grep on files, the tools of the compartment's MCP
//!   servers (cpt's among them), and WebFetch when the label allows `web` (public
//!   addresses only, no redirect followed unseen). No shell, no subagents.
//! * every tool call goes first to cpt's hook, as Claude Code's would (`PreToolUse`); a
//!   hook that fails, or does not answer, refuses the call.
//! * `SessionStart`, `Stop` and `SessionEnd` go to the hook too, so a conversation is tied
//!   to its launch, messages from other sessions are announced, and the end is recorded.
//! * conversations and what each call used are kept in the agent's folder, so `--resume`
//!   and `cpt cost` work as for the other agents. The API key is asked of `key_command`
//!   when the agent starts and kept in memory only.
//!
//! It runs as a one-off (`-p <task>`), as a line-by-line conversation on the terminal, or
//! as an ACP server for `cpt ask` (`acp`).

use crate::adapter::builtin::api::{CONFIG_FILE, CONVERSATIONS};
use crate::adapter::Usage;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

/// Model calls in one turn before the agent gives up on it.
const MAX_STEPS: usize = 60;
/// A file the Read tool returns whole; longer ones are cut, and say so.
const READ_LIMIT: usize = 256 * 1024;
const HOOK_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub protocol: String,
    pub url: String,
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
    pub max_tokens: u64,
    #[serde(default)]
    pub key_command: Vec<String>,
    /// A secret of the session's compartment, from the OS's store (`cpt secret set`).
    #[serde(default)]
    pub key_secret: Option<String>,
    #[serde(default)]
    pub compartment: Option<String>,
    pub auth: String,
    #[serde(default)]
    pub headers: Map<String, Value>,
    #[serde(default)]
    pub body: Map<String, Value>,
    pub hook: String,
    #[serde(default)]
    pub servers: Map<String, Value>,
    pub dir: String,
    pub home: String,
    /// The label allows `web`: the agent offers WebFetch.
    #[serde(default)]
    pub web: bool,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

// ---- the APIs ---------------------------------------------------------------------------

/// A tool the model may call.
#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// One answer of the API, read.
#[derive(Debug, Clone)]
pub struct Reply {
    /// The message to keep in the conversation, as the API gave it.
    pub message: Value,
    pub text: String,
    pub calls: Vec<Call>,
    /// The API stopped for a reason that ends the turn with an error.
    pub refused: Option<String>,
    /// The API paused the turn and wants the same request again.
    pub paused: bool,
    pub usage: Usage,
    /// Server-side compaction steps of the call (Anthropic's `compact_20260112`): their
    /// tokens are not in the call's top-level usage, and they are billed. Kept as records
    /// of their own (`<id>#compaction<n>`), so the call's record still shows the context
    /// as it was after the summary.
    pub compactions: Vec<Usage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Anthropic,
    OpenAi,
}

impl Protocol {
    pub fn of(name: &str) -> Result<Self, String> {
        match name {
            "anthropic" => Ok(Self::Anthropic),
            "openai" => Ok(Self::OpenAi),
            p => Err(format!("unknown protocol '{p}'")),
        }
    }

    /// The URL and body of the next call.
    pub fn request(self, c: &Config, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, Value) {
        let mut body = Value::Object(c.body.clone());
        match self {
            Self::Anthropic => {
                body["model"] = json!(c.model);
                body["max_tokens"] = json!(c.max_tokens);
                body["system"] = json!(system);
                body["messages"] = json!(messages);
                body["tools"] = tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect();
                // The conversation's prefix is the same call after call: cache it.
                if body.get("cache_control").is_none() {
                    body["cache_control"] = json!({ "type": "ephemeral" });
                }
                if let Some(e) = &c.effort {
                    body["output_config"]["effort"] = json!(e);
                }
                (format!("{}/v1/messages", c.url), body)
            }
            Self::OpenAi => {
                body["model"] = json!(c.model);
                let mut all = vec![json!({ "role": "system", "content": system })];
                all.extend(messages.iter().cloned());
                body["messages"] = json!(all);
                if !tools.is_empty() {
                    body["tools"] = tools
                        .iter()
                        .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } }))
                        .collect();
                }
                if let Some(e) = &c.effort {
                    body["reasoning_effort"] = json!(e);
                }
                (format!("{}/chat/completions", c.url), body)
            }
        }
    }

    pub fn headers(self, c: &Config, key: Option<&str>) -> Vec<(String, String)> {
        let mut h: Vec<(String, String)> = c.headers.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect();
        if self == Self::Anthropic && !h.iter().any(|(k, _)| k.eq_ignore_ascii_case("anthropic-version")) {
            h.push(("anthropic-version".into(), "2026-10-21".into()));
        }
        if let Some(k) = key {
            h.push(match c.auth.as_str() {
                "x-api-key" => ("x-api-key".into(), k.to_owned()),
                _ => ("authorization".into(), format!("Bearer {k}")),
            });
        }
        h
    }

    pub fn user(self, text: &str) -> Value {
        json!({ "role": "user", "content": text })
    }

    /// The messages that answer the calls, in order: (call, output, is_error).
    pub fn results(self, done: &[(Call, String, bool)]) -> Vec<Value> {
        match self {
            Self::Anthropic => vec![json!({ "role": "user", "content": done.iter().map(|(c, out, err)| json!({
                "type": "tool_result", "tool_use_id": c.id, "content": out, "is_error": err,
            })).collect::<Vec<_>>() })],
            Self::OpenAi => done.iter().map(|(c, out, _)| json!({ "role": "tool", "tool_call_id": c.id, "content": out })).collect(),
        }
    }

    pub fn reply(self, v: &Value, conversation: &str, now: i64) -> Result<Reply, String> {
        let run = std::env::var("CPT_RUN").ok();
        let mut usage = Usage { conversation: Some(conversation.to_owned()), time: Some(now), run, ..Usage::default() };
        let t = |x: &Value| x.as_u64().unwrap_or(0);
        match self {
            Self::Anthropic => {
                let content = v["content"].as_array().ok_or_else(|| format!("no content in the answer: {}", short(v)))?;
                let text = content.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("");
                let calls = content
                    .iter()
                    .filter(|b| b["type"] == "tool_use")
                    .map(|b| Call { id: b["id"].as_str().unwrap_or_default().to_owned(), name: b["name"].as_str().unwrap_or_default().to_owned(), input: b["input"].clone() })
                    .collect();
                let u = &v["usage"];
                let h1 = t(&u["cache_creation"]["ephemeral_1h_input_tokens"]);
                usage.id = v["id"].as_str().map(str::to_owned);
                usage.model = v["model"].as_str().map(str::to_owned);
                usage.input = t(&u["input_tokens"]);
                usage.output = t(&u["output_tokens"]);
                usage.cache_read = t(&u["cache_read_input_tokens"]);
                usage.cache_write_1h = h1;
                usage.cache_write = t(&u["cache_creation_input_tokens"]).saturating_sub(h1);
                usage.web_searches = t(&u["server_tool_use"]["web_search_requests"]);
                // As Claude Code records them (see the claude adapter).
                usage.speed = u["speed"].as_str().map(str::to_owned);
                usage.geo = u["inference_geo"].as_str().map(str::to_owned);
                let compactions = u["iterations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|i| i["type"] == "compaction")
                    .enumerate()
                    .map(|(n, i)| Usage {
                        id: usage.id.as_ref().map(|id| format!("{id}#compaction{n}")),
                        input: t(&i["input_tokens"]),
                        output: t(&i["output_tokens"]),
                        cache_read: t(&i["cache_read_input_tokens"]),
                        cache_write: t(&i["cache_creation_input_tokens"]),
                        cache_write_1h: 0,
                        web_searches: 0,
                        ..usage.clone()
                    })
                    .collect();
                let stop = v["stop_reason"].as_str().unwrap_or_default();
                let refused = (stop == "refusal").then(|| {
                    let d = &v["stop_details"];
                    format!("the model declined ({})", d["category"].as_str().or(d["explanation"].as_str()).unwrap_or("refusal"))
                });
                // `compaction`: paused after a summary (pause_after_compaction); asked again.
                Ok(Reply { message: json!({ "role": "assistant", "content": content }), text, calls, refused, paused: stop == "pause_turn" || stop == "compaction", usage, compactions })
            }
            Self::OpenAi => {
                let choice = &v["choices"][0];
                let m = &choice["message"];
                if m.is_null() {
                    return Err(format!("no message in the answer: {}", short(v)));
                }
                let calls = m["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let args = &c["function"]["arguments"];
                        let input = match args {
                            Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({ "_unparsed": s })),
                            other => other.clone(),
                        };
                        Call { id: c["id"].as_str().unwrap_or_default().to_owned(), name: c["function"]["name"].as_str().unwrap_or_default().to_owned(), input }
                    })
                    .collect();
                let u = &v["usage"];
                let cached = t(&u["prompt_tokens_details"]["cached_tokens"]);
                usage.id = v["id"].as_str().map(str::to_owned);
                usage.model = v["model"].as_str().map(str::to_owned);
                usage.input = t(&u["prompt_tokens"]).saturating_sub(cached);
                usage.cache_read = cached;
                usage.output = t(&u["completion_tokens"]);
                let mut message = m.clone();
                if let Value::Object(o) = &mut message {
                    o.retain(|_, v| !v.is_null());
                    o.entry("content").or_insert(json!(""));
                }
                let refused = (choice["finish_reason"] == "content_filter").then(|| "the API filtered the answer".to_owned());
                Ok(Reply { message, text: m["content"].as_str().unwrap_or_default().to_owned(), calls, refused, paused: false, usage, compactions: Vec::new() })
            }
        }
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    s.chars().take(300).collect()
}

// ---- the hook ---------------------------------------------------------------------------

/// What the hook said.
#[derive(Debug, Default, PartialEq)]
pub struct HookSays {
    pub deny: Option<String>,
    /// `Stop`: do not stop yet, for this reason.
    pub block: Option<String>,
}

/// Run the hook command with one event. `fail_closed`: an error refuses.
pub fn hook(command: &str, payload: &Value, fail_closed: bool) -> HookSays {
    let run = || -> Result<(String, bool), String> {
        let mut child = crate::platform::shell(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start the hook: {e}"))?;
        let input = payload.to_string();
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut stdout = child.stdout.take().ok_or("no stdout")?;
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stdout.read_to_string(&mut s);
            let _ = tx.send(s);
        });
        let out = match rx.recv_timeout(HOOK_TIMEOUT) {
            Ok(s) => s,
            Err(_) => {
                let _ = child.kill();
                return Err("the hook did not answer".into());
            }
        };
        let _ = writer.join();
        let status = child.wait().map_err(|e| e.to_string())?;
        Ok((out, status.success()))
    };
    match run() {
        Ok((out, ok)) => {
            if let Some(r) = crate::hook::denied_reason(&out) {
                return HookSays { deny: Some(r), block: None };
            }
            let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
            if v["decision"] == "block" {
                return HookSays { deny: None, block: Some(v["reason"].as_str().unwrap_or("continue").to_owned()) };
            }
            if !ok && fail_closed {
                return HookSays { deny: Some("the compartment check failed, so the call is refused".into()), block: None };
            }
            HookSays::default()
        }
        Err(e) if fail_closed => HookSays { deny: Some(format!("{e}; the call is refused")), block: None },
        Err(_) => HookSays::default(),
    }
}

// ---- MCP servers ------------------------------------------------------------------------

struct Server {
    name: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Server {
    fn start(name: &str, def: &Value) -> Result<Self, String> {
        let command = def["command"].as_str().ok_or_else(|| format!("MCP server '{name}': cpt's agent starts local servers only"))?;
        let mut cmd = Command::new(command);
        cmd.args(def["args"].as_array().into_iter().flatten().filter_map(Value::as_str));
        for (k, v) in def["env"].as_object().into_iter().flatten() {
            if let Some(v) = v.as_str() {
                cmd.env(k, v);
            }
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("MCP server '{name}': {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        Ok(Self { name: name.to_owned(), child, stdin, stdout, next: 1 })
    }

    fn send(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{v}").and_then(|_| self.stdin.flush()).map_err(|e| format!("MCP server '{}': {e}", self.name))
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let mut line = String::new();
        loop {
            line.clear();
            if self.stdout.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Err(format!("MCP server '{}' closed", self.name));
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v["id"] == json!(id) && v.get("method").is_none() {
                if let Some(e) = v.get("error") {
                    return Err(format!("MCP server '{}': {}", self.name, e["message"].as_str().unwrap_or("error")));
                }
                return Ok(v["result"].clone());
            }
            // A request of the server's own: the agent offers nothing.
            if v.get("method").is_some() && v.get("id").is_some() {
                self.send(&json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not offered" } }))?;
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Tool names the APIs take: letters, digits, `_` and `-`, at most 64.
fn tool_name(server: &str, tool: &str) -> Option<String> {
    let n = format!("mcp__{server}__{tool}");
    (n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(n)
}

// ---- the agent --------------------------------------------------------------------------

pub struct Agent {
    pub config: Config,
    protocol: Protocol,
    key: Option<String>,
    http: ureq::Agent,
    servers: Vec<Server>,
    /// The model's name of an MCP tool: (server index, the server's name of it).
    mcp_tools: Vec<(String, usize, String)>,
    pub tools: Vec<ToolDef>,
    system: String,
    pub conversation: String,
    pub messages: Vec<Value>,
    /// Lines for the person (servers that did not start, and the like).
    pub notes: Vec<String>,
}

fn file_tools(web: bool) -> Vec<ToolDef> {
    let path = |d: &str| json!({ "type": "string", "description": d });
    let def = |name: &str, description: &str, props: Value, required: &[&str]| ToolDef {
        name: name.into(),
        description: description.into(),
        schema: json!({ "type": "object", "properties": props, "required": required }),
    };
    let mut tools = vec![
        def(
            "Read",
            "Read a text file. Paths are relative to the working folder, or absolute.",
            json!({ "file_path": path("the file"), "offset": { "type": "integer", "description": "first line (1-based)" }, "limit": { "type": "integer", "description": "number of lines" } }),
            &["file_path"],
        ),
        def("Write", "Write a text file whole (made if missing, replaced if not).", json!({ "file_path": path("the file"), "content": { "type": "string" } }), &["file_path", "content"]),
        def(
            "Edit",
            "Replace text in a file: old_string must occur exactly once, unless replace_all.",
            json!({ "file_path": path("the file"), "old_string": { "type": "string" }, "new_string": { "type": "string" }, "replace_all": { "type": "boolean" } }),
            &["file_path", "old_string", "new_string"],
        ),
        def("List", "List a folder (default: the working folder).", json!({ "path": path("the folder") }), &[]),
        def(
            "Grep",
            "Find lines that contain a text (not a regular expression) in the files under a folder.",
            json!({ "pattern": { "type": "string" }, "path": path("the folder or file (default: the working folder)") }),
            &["pattern"],
        ),
    ];
    if web {
        tools.push(def(
            "WebFetch",
            "Fetch a public web page (http or https) as text. A redirect is not followed: its address comes back to fetch again.",
            json!({ "url": { "type": "string" } }),
            &["url"],
        ));
    }
    tools
}

fn new_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let h = crate::audit::sha256_hex(format!("{}-{}-{}", n.as_nanos(), std::process::id(), std::thread::current().name().unwrap_or("")).as_bytes());
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Agent {
    pub fn start(config: Config) -> Result<Self, String> {
        let protocol = Protocol::of(&config.protocol)?;
        let key = match config.key_command.split_first() {
            None if config.key_secret.is_some() => {
                let name = config.key_secret.as_deref().unwrap_or_default();
                let id = crate::CompartmentId::new(config.compartment.as_deref().ok_or("key_secret needs the session's compartment")?)?;
                let dir = crate::secrets::config_dir_from_env().ok_or("HOME is not set")?;
                Some(crate::secrets::Store::host(&dir)?.get(&id, name)?)
            }
            None => None,
            Some((prog, args)) => {
                let out = Command::new(prog).args(args).stdin(Stdio::null()).stderr(Stdio::inherit()).output().map_err(|e| format!("key_command {prog}: {e}"))?;
                if !out.status.success() {
                    return Err(format!("key_command {prog} failed ({})", out.status));
                }
                let k = String::from_utf8(out.stdout).map_err(|_| "the key is not text")?.trim().to_owned();
                if k.is_empty() {
                    return Err(format!("key_command {prog} printed no key"));
                }
                Some(k)
            }
        };
        let http: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(900))).http_status_as_error(false).build().into();
        let mut agent = Self {
            protocol,
            key,
            http,
            servers: Vec::new(),
            mcp_tools: Vec::new(),
            tools: file_tools(config.web),
            system: String::new(),
            conversation: String::new(),
            messages: Vec::new(),
            notes: Vec::new(),
            config,
        };
        let mut instructions = Vec::new();
        for (name, def) in agent.config.servers.clone() {
            let started = Server::start(&name, &def).and_then(|mut s| {
                let init = s.call("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "cpt-agent", "version": env!("CARGO_PKG_VERSION") } }))?;
                s.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
                let list = s.call("tools/list", json!({}))?;
                Ok((s, init, list))
            });
            match started {
                Ok((s, init, list)) => {
                    if let Some(i) = init["instructions"].as_str() {
                        instructions.push(format!("## {name}\n{i}"));
                    }
                    let idx = agent.servers.len();
                    for t in list["tools"].as_array().into_iter().flatten() {
                        let Some(tn) = t["name"].as_str() else { continue };
                        let Some(n) = tool_name(&name, tn) else { continue };
                        let schema = if t["inputSchema"].is_object() { t["inputSchema"].clone() } else { json!({ "type": "object" }) };
                        agent.tools.push(ToolDef { name: n.clone(), description: t["description"].as_str().unwrap_or_default().chars().take(1024).collect(), schema });
                        agent.mcp_tools.push((n, idx, tn.to_owned()));
                    }
                    agent.servers.push(s);
                }
                Err(e) => agent.notes.push(e),
            }
        }
        agent.system = format!(
            "You work in the folder {dir}, for one compartment. Use the tools to read and write files; there is no shell. \
             What you may read and write is checked before each tool call: a refused call says why, and is not to be worked around. \
             Answer in the language the person writes in.{more}",
            dir = agent.config.dir,
            more = if instructions.is_empty() { String::new() } else { format!("\n\n# Tools of the MCP servers\n{}", instructions.join("\n\n")) },
        );
        Ok(agent)
    }

    fn conv_path(&self, ext: &str) -> PathBuf {
        Path::new(&self.config.home).join(CONVERSATIONS).join(format!("{}.{ext}", self.conversation))
    }

    fn event(&self, name: &str, more: Value) -> Value {
        let mut v = json!({ "hook_event_name": name, "session_id": self.conversation, "cwd": self.config.dir });
        if let (Value::Object(a), Value::Object(b)) = (&mut v, more) {
            a.extend(b);
        }
        v
    }

    /// A new conversation, or an earlier one to go on with; tells the hook.
    pub fn open(&mut self, resume: Option<&str>) -> Result<(), String> {
        match resume {
            Some(id) => {
                if !valid_id(id) {
                    return Err(format!("'{id}' is not a conversation id"));
                }
                self.conversation = id.to_owned();
                let text = std::fs::read_to_string(self.conv_path("json")).map_err(|_| format!("no conversation '{id}' in this compartment"))?;
                let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                if v["protocol"] != self.config.protocol {
                    return Err(format!("conversation '{id}' was held with another API"));
                }
                self.messages = v["messages"].as_array().cloned().unwrap_or_default();
            }
            None => {
                self.conversation = new_id();
                self.messages.clear();
            }
        }
        let dir = Path::new(&self.config.home).join(CONVERSATIONS);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        hook(&self.config.hook, &self.event("SessionStart", json!({ "source": if resume.is_some() { "resume" } else { "startup" } })), false);
        Ok(())
    }

    pub fn close(&mut self, reason: &str) {
        if !self.conversation.is_empty() {
            hook(&self.config.hook, &self.event("SessionEnd", json!({ "reason": reason })), false);
        }
    }

    fn save(&self) -> Result<(), String> {
        let p = self.conv_path("json");
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let v = json!({ "protocol": self.config.protocol, "model": self.config.model, "messages": self.messages });
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| format!("cannot keep the conversation: {e}"))
    }

    fn record(&self, u: &Usage) -> Result<(), String> {
        let p = self.conv_path("usage.jsonl");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| e.to_string())?;
        writeln!(f, "{}", serde_json::to_string(u).unwrap_or_default()).map_err(|e| e.to_string())
    }

    fn post(&self) -> Result<Value, String> {
        let (url, body) = self.protocol.request(&self.config, &self.system, &self.tools, &self.messages);
        let text = body.to_string();
        let mut wait = Duration::from_secs(2);
        for attempt in 0..5 {
            let mut req = self.http.post(&url).header("content-type", "application/json");
            for (k, v) in self.protocol.headers(&self.config, self.key.as_deref()) {
                req = req.header(k, v);
            }
            match req.send(text.as_str()) {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
                    let out = resp.body_mut().with_config().limit(64 << 20).read_to_string().map_err(|e| format!("{url}: {e}"))?;
                    if status == 200 {
                        return serde_json::from_str(&out).map_err(|e| format!("{url}: {e}"));
                    }
                    let again = matches!(status, 408 | 409 | 429 | 500..=599) && attempt < 4;
                    if !again {
                        let v: Value = serde_json::from_str(&out).unwrap_or(json!(out));
                        let msg = v["error"]["message"].as_str().map(str::to_owned).unwrap_or_else(|| short(&v));
                        return Err(format!("{url}: {status}: {msg}"));
                    }
                    std::thread::sleep(retry_after.map(Duration::from_secs).unwrap_or(wait).min(Duration::from_secs(60)));
                }
                Err(e) if attempt < 4 => {
                    let _ = e;
                    std::thread::sleep(wait);
                }
                Err(e) => return Err(format!("{url}: {e}")),
            }
            wait *= 2;
        }
        Err(format!("{url}: no answer"))
    }

    /// One task, to the end of the model's turn: its last words.
    pub fn turn(&mut self, task: &str) -> Result<String, String> {
        self.messages.push(self.protocol.user(task));
        let result = self.run_turn();
        self.save()?;
        result
    }

    fn run_turn(&mut self) -> Result<String, String> {
        let mut last = String::new();
        for _ in 0..MAX_STEPS {
            let v = self.post()?;
            let reply = self.protocol.reply(&v, &self.conversation, crate::clock::now_unix())?;
            if let Err(e) = reply.compactions.iter().chain([&reply.usage]).try_for_each(|u| self.record(u)) {
                eprintln!("cpt agent: what this call used is not kept: {e}");
            }
            self.messages.push(reply.message.clone());
            if !reply.text.trim().is_empty() {
                last = reply.text.clone();
            }
            if let Some(r) = reply.refused {
                return Err(r);
            }
            if reply.paused {
                continue;
            }
            if reply.calls.is_empty() {
                let says = hook(&self.config.hook, &self.event("Stop", json!({ "stop_hook_active": false })), false);
                if let Some(reason) = says.block {
                    self.messages.push(self.protocol.user(&format!("[cpt] {reason}")));
                    continue;
                }
                return Ok(last);
            }
            let mut done = Vec::new();
            for c in reply.calls {
                let (out, err) = self.use_tool(&c);
                done.push((c, out, err));
            }
            self.messages.extend(self.protocol.results(&done));
        }
        Err(format!("the turn took more than {MAX_STEPS} model calls"))
    }

    /// Run a tool call the hook allows: (output, is_error).
    fn use_tool(&mut self, c: &Call) -> (String, bool) {
        let known = self.tools.iter().any(|t| t.name == c.name);
        if !known {
            return (format!("there is no tool '{}'", c.name), true);
        }
        let says = hook(&self.config.hook, &self.event("PreToolUse", json!({ "tool_name": c.name, "tool_input": c.input })), true);
        if let Some(r) = says.deny {
            return (format!("refused: {r}"), true);
        }
        let r = match self.mcp_tools.iter().find(|(n, ..)| *n == c.name) {
            Some((_, i, tool)) => {
                let (i, tool) = (*i, tool.clone());
                self.servers[i].call("tools/call", json!({ "name": tool, "arguments": c.input })).map(|r| {
                    let text: Vec<String> = r["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|b| b["text"].as_str().map(str::to_owned).unwrap_or_else(|| b.to_string()))
                        .collect();
                    (text.join("\n"), r["isError"] == true)
                })
            }
            None if c.name == "WebFetch" => web_fetch(&c.input),
            None => file_tool(&c.name, &c.input, Path::new(&self.config.dir)).map(|o| (o, false)),
        };
        r.unwrap_or_else(|e| (e, true))
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.servers.clear();
    }
}

/// Where an address may not lead: this machine, and private, shared and link-local networks.
pub fn private_address(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || o[0] == 0 || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            a.is_loopback() || a.is_unspecified() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || a.to_ipv4_mapped().is_some_and(|v| private_address(IpAddr::V4(v)))
        }
    }
}

/// WebFetch, once the hook has allowed `web`: (text, is_error).
/// A resolver that gives only the addresses WebFetch checked.
#[derive(Debug)]
struct Pinned(Vec<std::net::SocketAddr>);

impl ureq::unversioned::resolver::Resolver for Pinned {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut out = self.empty();
        for a in self.0.iter().take(16) {
            out.push(*a);
        }
        if self.0.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(out)
    }
}

fn web_fetch(a: &Value) -> Result<(String, bool), String> {
    let url = a["url"].as_str().ok_or("WebFetch needs url")?;
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).ok_or("WebFetch takes http and https addresses")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = match host_port.strip_prefix('[') {
        Some(v6) => {
            let (h, p) = v6.split_once(']').ok_or("bad address")?;
            (h.to_owned(), p.strip_prefix(':').and_then(|p| p.parse().ok()))
        }
        None => match host_port.rsplit_once(':') {
            Some((h, p)) => (h.to_owned(), p.parse().ok()),
            None => (host_port.to_owned(), None),
        },
    };
    let port = port.unwrap_or(if url.starts_with("https") { 443 } else { 80 });
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    if addrs.is_empty() || addrs.iter().any(|s| private_address(s.ip())) {
        return Err(format!("{host} is on this machine or a private network; WebFetch reaches public addresses only"));
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    // Connect to the addresses just checked, not to what a second lookup returns (a host
    // that answers with a public address, then a private one).
    let http = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), Pinned(addrs));
    let mut resp = http.get(url).header("user-agent", "cpt-agent").call().map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        let to = resp.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("");
        return Ok((format!("{status}: redirected to {to} (fetch it to follow)"), false));
    }
    let body = resp.body_mut().with_config().limit(4 << 20).read_to_string().map_err(|e| format!("{url}: {e}"))?;
    let mut text = if body.trim_start().starts_with('<') { html_text(&body) } else { body };
    if text.len() > READ_LIMIT {
        let mut cut = READ_LIMIT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n[cut]");
    }
    Ok((format!("{status}\n{text}"), status >= 400))
}

/// The text of an HTML page: no scripts, styles or tags, blank runs folded.
fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let lower: String = rest.chars().take(8).collect::<String>().to_ascii_lowercase();
        let skip_to = if lower.starts_with("<script") { Some("</script") } else if lower.starts_with("<style") { Some("</style") } else { None };
        if let Some(end) = skip_to {
            let pos = rest.to_ascii_lowercase().find(end).unwrap_or(rest.len());
            rest = &rest[pos..];
        }
        match rest.find('>') {
            Some(j) => {
                out.push(' ');
                rest = &rest[j + 1..];
            }
            None => rest = "",
        }
    }
    out.push_str(rest);
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ");
    out.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Open an existing file the hook judged, refusing if it was swapped for a link (or
/// another file) between the hook's look and now: the file opened must be the one found
/// at the path's real location, with no link on the way.
fn open_same(p: &Path, write: bool) -> Result<std::fs::File, String> {
    let real = p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))?;
    let before = std::fs::symlink_metadata(&real).map_err(|e| format!("{}: {e}", p.display()))?;
    if !before.is_file() {
        return Err(format!("{} is not a file", p.display()));
    }
    let f = std::fs::OpenOptions::new().read(true).write(write).open(&real).map_err(|e| format!("{}: {e}", p.display()))?;
    let after = f.metadata().map_err(|e| e.to_string())?;
    let again = p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))?;
    if crate::platform::file_id(&after) != crate::platform::file_id(&before) || again != real {
        return Err(format!("{} changed while it was opened; refused", p.display()));
    }
    Ok(f)
}

fn read_same(p: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut b = Vec::new();
    open_same(p, false)?.read_to_end(&mut b).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(b)
}

/// Write a file the hook judged: an existing one through [`open_same`], a new one created
/// where nothing is (not through a link).
fn write_same(p: &Path, content: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = if std::fs::symlink_metadata(p).is_ok() {
        let f = open_same(p, true)?;
        f.set_len(0).map_err(|e| format!("{}: {e}", p.display()))?;
        f
    } else {
        std::fs::OpenOptions::new().write(true).create_new(true).open(p).map_err(|e| format!("{}: {e}", p.display()))?
    };
    f.write_all(content).map_err(|e| format!("{}: {e}", p.display()))
}

/// A file tool, once the hook has allowed it.
pub fn file_tool(name: &str, a: &Value, dir: &Path) -> Result<String, String> {
    let path = |k: &str| -> Option<PathBuf> { a[k].as_str().filter(|s| !s.is_empty()).map(|s| dir.join(s)) };
    let need = |k: &str| path(k).ok_or_else(|| format!("{name} needs {k}"));
    let text = |k: &str| a[k].as_str().map(str::to_owned).ok_or_else(|| format!("{name} needs {k}"));
    match name {
        "Read" => {
            let p = need("file_path")?;
            let bytes = read_same(&p)?;
            let all = String::from_utf8_lossy(&bytes);
            let from = a["offset"].as_u64().unwrap_or(1).max(1) as usize - 1;
            let n = a["limit"].as_u64().map(|n| n as usize).unwrap_or(usize::MAX);
            let mut out: String = all.lines().skip(from).take(n).collect::<Vec<_>>().join("\n");
            if out.len() > READ_LIMIT {
                let mut cut = READ_LIMIT;
                while !out.is_char_boundary(cut) {
                    cut -= 1;
                }
                out.truncate(cut);
                out.push_str("\n[cut: the file goes on; read on with offset and limit]");
            }
            Ok(out)
        }
        "Write" => {
            let p = need("file_path")?;
            let content = text("content")?;
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            write_same(&p, content.as_bytes())?;
            Ok(format!("wrote {} ({} bytes)", p.display(), content.len()))
        }
        "Edit" => {
            let p = need("file_path")?;
            let (old, new) = (text("old_string")?, text("new_string")?);
            if old.is_empty() {
                return Err("old_string is empty".into());
            }
            let body = String::from_utf8(read_same(&p)?).map_err(|_| format!("{} is not text", p.display()))?;
            let n = body.matches(&old).count();
            let all = a["replace_all"] == true;
            if n == 0 || (n > 1 && !all) {
                return Err(format!("old_string occurs {n} times in {}", p.display()));
            }
            let out = if all { body.replace(&old, &new) } else { body.replacen(&old, &new, 1) };
            write_same(&p, out.as_bytes())?;
            Ok(format!("edited {} ({n} place(s))", p.display()))
        }
        "List" => {
            let p = path("path").unwrap_or_else(|| dir.to_path_buf());
            let mut names: Vec<String> = std::fs::read_dir(&p)
                .map_err(|e| format!("{}: {e}", p.display()))?
                .flatten()
                .map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if e.file_type().is_ok_and(|t| t.is_dir()) { format!("{n}/") } else { n }
                })
                .collect();
            names.sort();
            Ok(names.join("\n"))
        }
        "Grep" => {
            let pattern = text("pattern")?;
            let p = path("path").unwrap_or_else(|| dir.to_path_buf());
            let mut found = Vec::new();
            grep(&p, &pattern, &mut found, 0);
            if found.is_empty() {
                return Ok("no match".into());
            }
            Ok(found.join("\n"))
        }
        t => Err(format!("there is no tool '{t}'")),
    }
}

/// Lines with the text, under a folder; symlinks are not followed, hidden folders skipped.
fn grep(p: &Path, pattern: &str, found: &mut Vec<String>, depth: usize) {
    if found.len() >= 200 || depth > 12 {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(p) else { return };
    if meta.is_dir() {
        let Ok(entries) = std::fs::read_dir(p) else { return };
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for e in entries {
            if e.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            grep(&e, pattern, found, depth + 1);
        }
    } else if meta.is_file() && meta.len() < 4 << 20 {
        let Ok(text) = std::fs::read_to_string(p) else { return };
        for (i, l) in text.lines().enumerate() {
            if l.contains(pattern) {
                found.push(format!("{}:{}: {}", p.display(), i + 1, l.chars().take(300).collect::<String>()));
                if found.len() >= 200 {
                    return;
                }
            }
        }
    }
}

// ---- how it runs ------------------------------------------------------------------------

/// `cpt agent --config <file> [--resume <id>] [-p <task> | acp]`.
pub fn main(args: &[&str]) -> Result<(), String> {
    let (mut config, mut resume, mut task, mut acp, mut rest) = (None, None, None, false, args);
    loop {
        match rest {
            ["--config", c, tail @ ..] => (config, rest) = (Some(*c), tail),
            ["--resume", r, tail @ ..] => (resume, rest) = (Some(*r), tail),
            ["-p" | "--print", t, tail @ ..] => (task, rest) = (Some(*t), tail),
            ["acp", tail @ ..] => (acp, rest) = (true, tail),
            [] => break,
            _ => return Err("usage: cpt agent --config <file> [--resume <conversation>] [-p <task> | acp]".into()),
        }
    }
    let path = config.ok_or("cpt agent runs under cpt run")?;
    let config = Config::load(Path::new(path))?;
    launched_by_cpt_run(path, &config)?;
    let mut agent = Agent::start(config)?;
    for n in &agent.notes {
        eprintln!("cpt agent: {n}");
    }
    if acp {
        return serve_acp(&mut agent);
    }
    agent.open(resume)?;
    eprintln!("cpt agent: conversation {}", agent.conversation);
    let result = match task {
        Some(t) => agent.turn(t).map(|a| println!("{a}")),
        None => {
            let stdin = std::io::stdin();
            let mut out = Ok(());
            loop {
                eprint!("> ");
                let mut line = String::new();
                match stdin.lock().read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if matches!(line, "/exit" | "/quit") {
                    break;
                }
                match agent.turn(line) {
                    Ok(a) => println!("{a}\n"),
                    Err(e) => {
                        eprintln!("cpt agent: {e}");
                        out = Err(e);
                    }
                }
            }
            out.or(Ok(()))
        }
    };
    agent.close("other");
    result
}

/// cpt's own agent runs only with the settings `cpt run` wrote for the running launch: the
/// launch's start (in the tree's audit log, which sessions cannot write) names the file and
/// its hash. A session that wrote its own settings, with no hook in them, is refused.
fn launched_by_cpt_run(path: &str, c: &Config) -> Result<(), String> {
    let no = || "cpt agent runs only as cpt run starts it".to_owned();
    let run = std::env::var("CPT_RUN").map_err(|_| no())?;
    if !path.ends_with(CONFIG_FILE) {
        return Err(no());
    }
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let sha = crate::audit::sha256_hex(&text);
    let root = crate::find_root(Path::new(&c.dir)).ok_or_else(no)?;
    let index = crate::index::load(&root)?;
    let launch = index.launch(&run)?.filter(|e| e.start["tool"] == "cpt run").ok_or_else(no)?;
    let start = &launch.start;
    let ended = launch.finished.is_some();
    let named = start["files_sha256"].as_object().is_some_and(|m| m.iter().any(|(f, h)| Path::new(f).ends_with(CONFIG_FILE) && f.as_str() == path && h == sha.as_str()));
    if ended || !named || start["agent_home"].as_str() != Some(c.home.as_str()) {
        return Err(no());
    }
    Ok(())
}

/// The Agent Client Protocol on stdio, for `cpt ask`: one session at a time.
fn serve_acp(agent: &mut Agent) -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut send = |v: Value| -> Result<(), String> { writeln!(out, "{v}").and_then(|_| out.flush()).map_err(|e| e.to_string()) };
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
        let (Some(method), id) = (m["method"].as_str(), m.get("id").cloned()) else { continue };
        let p = &m["params"];
        let result: Result<Value, String> = match method {
            "initialize" => Ok(json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": true }, "authMethods": [],
                                       "agentInfo": { "name": "cpt-agent", "version": env!("CARGO_PKG_VERSION") } })),
            "session/new" => {
                agent.close("other");
                agent.open(None).map(|_| json!({ "sessionId": agent.conversation }))
            }
            "session/load" => {
                agent.close("other");
                agent.open(p["sessionId"].as_str()).map(|_| Value::Null)
            }
            "session/prompt" => {
                if p["sessionId"].as_str() != Some(agent.conversation.as_str()) {
                    Err("no such session".into())
                } else {
                    let task: Vec<&str> = p["prompt"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect();
                    agent.turn(&task.join("\n")).and_then(|answer| {
                        send(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": agent.conversation,
                                     "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": answer } } } }))?;
                        Ok(json!({ "stopReason": "end_turn" }))
                    })
                }
            }
            "session/cancel" => continue,
            _ => Err(format!("{method} is not offered")),
        };
        if let Some(id) = id {
            send(match result {
                Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
                Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": e } }),
            })?;
        }
    }
    agent.close("other");
    Ok(())
}
