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

use crate::adapter::builtin::api::{CONFIG_FILE, CONVERSATIONS, SKILLS};
use crate::adapter::Usage;
use cpt_adapter::ask_event::{acp_server as acp, AskEvent};
use cpt_services::act::ANSWER_WAIT;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Model calls in one turn before the agent gives up on it.
const MAX_STEPS: usize = 60;
/// A file the Read tool returns whole; longer ones are cut, and say so.
const READ_LIMIT: usize = 256 * 1024;
/// The skills given whole in the instructions, in bytes; past it a skill is named with where to
/// read it.
const SKILLS_WHOLE: usize = 48 * 1024;
const HOOK_TIMEOUT: Duration = Duration::from_secs(60);
/// The most of what `key_command` prints that is read: a key, not a file.
const KEY_OUTPUT: usize = 64 << 10;
/// The most of the hook's answer that is read: a longer one is cut, and refuses.
const HOOK_OUTPUT: usize = 1 << 20;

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

// How a call is written and its answer read is the adapter crate's (`cpt_adapter::llm_api`).
pub use cpt_adapter::llm_api::{Call, Endpoint, Protocol, Reply, ToolDef};

impl Config {
    /// What the protocol reads of the settings.
    pub fn endpoint(&self) -> Endpoint {
        Endpoint {
            url: self.url.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            max_tokens: self.max_tokens,
            auth: self.auth.clone(),
            headers: self.headers.clone(),
            body: self.body.clone(),
        }
    }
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
    let run = || -> Result<Heard, String> {
        let bounds = crate::runtime::Bounds {
            stdin: crate::runtime::Stdin::Bytes(payload.to_string().into_bytes()),
            ..crate::runtime::Bounds::new(Some(HOOK_TIMEOUT), HOOK_OUTPUT)
        };
        let ran = crate::runtime::run_bounded(crate::platform::shell(command), bounds).map_err(|e| format!("cannot start the hook: {e}"))?;
        if ran.timed_out {
            return Err("the hook did not answer".into());
        }
        Ok(Heard { out: String::from_utf8_lossy(&ran.output.stdout).into_owned(), ok: ran.output.status.success(), cut: ran.truncated.stdout })
    };
    says(run(), fail_closed)
}

/// What was read of the hook's answer.
struct Heard {
    out: String,
    /// It exited with success.
    ok: bool,
    /// Not all of it was read: what was is not its answer.
    cut: bool,
}

/// What the hook's answer says. A cut answer is never read: it refuses, as a deny cut off
/// could otherwise read as no deny.
fn says(heard: Result<Heard, String>, fail_closed: bool) -> HookSays {
    match heard {
        Ok(Heard { cut: true, .. }) => HookSays { deny: Some("the hook's answer was cut, so the call is refused".into()), block: None },
        Ok(Heard { out, ok, cut: false }) => {
            if let Some(r) = crate::adapter::fallback_denied_reason(&out) {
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
    session: crate::stdio_rpc::Session,
}

impl Server {
    fn start(name: &str, def: &Value) -> Result<Self, String> {
        let command = def["command"].as_str().ok_or_else(|| format!("MCP server '{name}': cpt's agent starts local servers only"))?;
        // Found on the PATH the server gets: its own setting's, else this process's.
        let path = def["env"]["PATH"].as_str().map(std::ffi::OsString::from).or_else(|| std::env::var_os("PATH"));
        let program = cpt_client::platform::program(command, path.as_deref()).map_err(|e| format!("MCP server '{name}': {e}"))?;
        let mut cmd = Command::new(program);
        cmd.args(def["args"].as_array().into_iter().flatten().filter_map(Value::as_str));
        for (k, v) in def["env"].as_object().into_iter().flatten() {
            if let Some(v) = v.as_str() {
                cmd.env(k, v);
            }
        }
        cmd.stderr(Stdio::null());
        // Not isolated: the server stays in cpt agent's group (cpt ask's agent group), which
        // cpt ask asks to end and kills as a whole (see `stdio_rpc::Lines::start`).
        let session = crate::stdio_rpc::Session::start(cmd).map_err(|e| format!("MCP server '{name}': {e}"))?;
        Ok(Self { name: name.to_owned(), session })
    }

    /// Each answer within the time cpt gives a connector's ([`ANSWER_WAIT`]).
    fn until() -> std::time::Instant {
        std::time::Instant::now() + Duration::from_secs(ANSWER_WAIT)
    }

    fn initialize(&mut self) -> Result<Value, String> {
        let init = self.session.initialize("cpt-agent", Self::until());
        init.and_then(|m| cpt_adapter::mcp::result(&m).map_err(crate::stdio_rpc::Failure::Answered))
            .map_err(|f| f.text(&format!("MCP server '{}'", self.name), "initialize"))
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.session.call(method, params, Self::until()).map_err(|f| f.text(&format!("MCP server '{}'", self.name), method))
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
    protocol: &'static dyn Protocol,
    endpoint: Endpoint,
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
        def(
            "Write",
            "Write a text file whole (made if missing, replaced if not).",
            json!({ "file_path": path("the file"), "content": { "type": "string" } }),
            &["file_path", "content"],
        ),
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

fn new_id() -> Result<String, String> {
    cpt_client::uuid4("")
}

/// The key `key_command` prints, asked once, within `deadline`. It stays in cpt's process
/// group and shares cpt's stderr, so one that asks for a password at the terminal can; at
/// the deadline it is stopped.
fn key_from(prog: &str, args: &[String], deadline: Duration) -> Result<String, String> {
    let program = cpt_client::platform::program_on_path(prog).map_err(|e| format!("key_command: {e}"))?;
    let mut c = Command::new(program);
    c.args(args);
    let bounds = crate::runtime::Bounds { group: false, ..crate::runtime::Bounds::new(Some(deadline), KEY_OUTPUT) };
    let ran = crate::runtime::run_bounded(c, bounds).map_err(|e| format!("key_command {prog}: {e}"))?;
    if ran.timed_out {
        return Err(format!(
            "key_command {prog} printed no key within {} s and was stopped: make it answer sooner (unlock its store first), or keep the key with `cpt secret set` and name it in key_secret",
            deadline.as_secs()
        ));
    }
    if !ran.output.status.success() {
        return Err(format!("key_command {prog} failed ({})", ran.output.status));
    }
    if ran.truncated.stdout {
        return Err(format!("key_command {prog} printed more than {} KiB, or left its output open; that is not a key", KEY_OUTPUT >> 10));
    }
    let k = String::from_utf8(ran.output.stdout).map_err(|_| "the key is not text")?.trim().to_owned();
    if k.is_empty() {
        return Err(format!("key_command {prog} printed no key"));
    }
    Ok(k)
}

/// The session's skills for the instructions: whole while they fit (a kit's role has one or
/// two), then by name, description and file. cpt placed them at this launch (`skills::place`).
fn skills_of(home: &Path) -> String {
    let mut found: Vec<PathBuf> =
        std::fs::read_dir(home.join(SKILLS)).into_iter().flatten().flatten().map(|e| e.path().join("SKILL.md")).filter(|p| p.is_file()).collect();
    found.sort();
    let mut out = String::new();
    let mut whole = 0;
    for p in found {
        // One too long to read here, or not text, is still named, for the Read tool to say why.
        let text = cpt_client::files::read_text_at_most(&p, READ_LIMIT as u64).unwrap_or_default();
        let name = p.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        if !text.is_empty() && whole + text.len() <= SKILLS_WHOLE {
            whole += text.len();
            out.push_str(&format!("\n\n## {name}\n{}", text.trim()));
        } else {
            let about = text.lines().find_map(|l| l.strip_prefix("description:")).unwrap_or_default().trim().chars().take(1024).collect::<String>();
            out.push_str(&format!("\n\n## {name}\n{about}\nRead {} before doing this.", p.display()));
        }
    }
    if out.is_empty() {
        out
    } else {
        format!("\n\n# Skills\nHow work of a kind is done here. When a task is of that kind, follow its skill.{out}")
    }
}

fn valid_id(id: &str) -> bool {
    crate::name::id_ok(id)
}

impl Agent {
    pub fn start(config: Config) -> Result<Self, String> {
        let protocol = cpt_adapter::llm_api::protocol(&config.protocol)?;
        let endpoint = config.endpoint();
        let key = match config.key_command.split_first() {
            None if config.key_secret.is_some() => {
                let name = config.key_secret.as_deref().unwrap_or_default();
                let id = crate::CompartmentId::new(config.compartment.as_deref().ok_or("key_secret needs the session's compartment")?)?;
                let dir = cpt_client::env::config_dir().ok_or("HOME is not set")?;
                Some(crate::secrets::Store::host(&dir)?.get(&id, name)?)
            }
            None => None,
            Some((prog, args)) => Some(key_from(prog, args, crate::runtime::ANSWER_DEADLINE)?),
        };
        let http: ureq::Agent =
            ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(900))).max_redirects(0).http_status_as_error(false).build().into();
        let mut agent = Self {
            protocol,
            endpoint,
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
                let init = s.initialize()?;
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
                        agent.tools.push(ToolDef {
                            name: n.clone(),
                            description: t["description"].as_str().unwrap_or_default().chars().take(1024).collect(),
                            schema,
                        });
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
             Answer in the language the person writes in.{skills}{more}",
            dir = agent.config.dir,
            skills = skills_of(Path::new(&agent.config.home)),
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
                self.conversation = new_id()?;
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
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let v = json!({ "protocol": self.config.protocol, "model": self.config.model, "messages": self.messages });
        cpt_client::files::replace(&p, v.to_string().as_bytes()).map_err(|e| format!("cannot keep the conversation in {}: {e}", p.display()))
    }

    fn record(&self, u: &Usage) -> Result<(), String> {
        let p = self.conv_path("usage.jsonl");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| e.to_string())?;
        writeln!(f, "{}", serde_json::to_string(u).unwrap_or_default()).map_err(|e| e.to_string())
    }

    fn post(&self) -> Result<Value, String> {
        let (url, text) = self.protocol.encode(&self.endpoint, &self.system, &self.tools, &self.messages);
        let mut wait = Duration::from_secs(2);
        for attempt in 0..5 {
            let mut req = self.http.post(&url).header("content-type", "application/json");
            for (k, v) in self.protocol.headers(&self.endpoint, self.key.as_deref()) {
                req = req.header(k, v);
            }
            match req.send(text.as_str()) {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    if status == 200 {
                        let out = crate::webread::body_text(resp.body_mut(), 64 << 20).map_err(|_| "could not read API response (64 MiB limit)")?;
                        return self.protocol.decode(&out);
                    }
                    if !matches!(status, 408 | 409 | 429 | 500..=599) || attempt == 4 {
                        let said = crate::webread::body_text(resp.body_mut(), 64 << 10).unwrap_or_default();
                        return Err(self.protocol.http_error(status, &said));
                    }
                    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
                    drop(resp);
                    std::thread::sleep(retry_after.map(Duration::from_secs).unwrap_or(wait).min(Duration::from_secs(60)));
                }
                Err(_) if attempt < 4 => std::thread::sleep(wait),
                Err(_) => return Err("API request failed: check the endpoint and network connection".into()),
            }
            wait *= 2;
        }
        Err("API returned no answer".into())
    }

    /// One task, to the end of the model's turn: its last words.
    pub fn turn(&mut self, task: &str) -> Result<String, String> {
        self.turn_with(task, &mut |_| {})
    }

    /// [`Agent::turn`], telling each tool call as it starts and ends.
    pub fn turn_with(&mut self, task: &str, on: &mut dyn FnMut(AskEvent)) -> Result<String, String> {
        self.messages.push(self.protocol.user(task));
        let result = self.run_turn(on);
        self.save()?;
        result
    }

    fn run_turn(&mut self, on: &mut dyn FnMut(AskEvent)) -> Result<String, String> {
        let mut last = String::new();
        for _ in 0..MAX_STEPS {
            let v = self.post()?;
            let reply = self.protocol.reply(&v, &self.conversation, crate::clock::now_unix(), std::env::var("CPT_RUN").ok())?;
            if let Err(e) = reply.compactions.iter().chain([&reply.usage]).try_for_each(|u| self.record(u)) {
                eprintln!("cpt agent: what this call used is not kept: {e}");
            }
            if let Some(r) = reply.refused {
                return Err(r);
            }
            self.messages.push(reply.message);
            if !reply.text.trim().is_empty() {
                last = reply.text;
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
                on(AskEvent::Tool { id: c.id.clone(), title: c.name.clone(), status: "started".into() });
                let (out, err) = self.use_tool(&c);
                on(AskEvent::Tool { id: c.id.clone(), title: c.name.clone(), status: if err { "failed" } else { "completed" }.into() });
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
                self.servers[i].call("tools/call", cpt_adapter::mcp::tools_call(&tool, &c.input)).map(|r| {
                    let text: Vec<String> =
                        r["content"].as_array().into_iter().flatten().map(|b| b["text"].as_str().map(str::to_owned).unwrap_or_else(|| b.to_string())).collect();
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

/// WebFetch, once the hook has allowed `web`: (text, is_error).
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
    if addrs.is_empty() || addrs.iter().any(|s| crate::egress::internal(s.ip())) {
        return Err(format!("{host} is on this machine or a private network; WebFetch reaches public addresses only"));
    }
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).max_redirects(0).http_status_as_error(false).build();
    // Connect to the addresses just checked, not to what a second lookup returns (a host
    // that answers with a public address, then a private one).
    let http = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), crate::egress::Pinned(addrs));
    let mut resp = http.get(url).header("user-agent", "cpt-agent").call().map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        let to = resp.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("");
        return Ok((format!("{status}: redirected to {to} (fetch it to follow)"), false));
    }
    let body = crate::webread::body_text(resp.body_mut(), 4 << 20).map_err(|e| format!("{url}: {e}"))?;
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
        let skip_to = if lower.starts_with("<script") {
            Some("</script")
        } else if lower.starts_with("<style") {
            Some("</style")
        } else {
            None
        };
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
fn open_same(p: &Path, write: bool) -> Result<std::fs::File, crate::CptError> {
    if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(crate::CptError::refused(format!("{} is a link; refused", p.display())));
    }
    let real = p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))?;
    if !p.parent().and_then(|d| d.canonicalize().ok()).is_some_and(|d| p.file_name().is_some_and(|n| d.join(n) == real)) {
        return Err(crate::CptError::refused(format!("{} is a link; refused", p.display())));
    }
    let before = std::fs::symlink_metadata(&real).map_err(|e| format!("{}: {e}", p.display()))?;
    if !before.is_file() {
        return Err(format!("{} is not a file", p.display()).into());
    }
    let f = if write {
        std::fs::OpenOptions::new().read(true).write(true).open(&real).map_err(|e| format!("{}: {e}", p.display()))?
    } else {
        crate::platform::open_in_place(&real).map_err(|e| format!("{}: {e}", p.display()))?
    };
    let after = f.metadata().map_err(|e| e.to_string())?;
    let again = p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))?;
    if crate::platform::file_id(&after) != crate::platform::file_id(&before) || again != real {
        return Err(crate::CptError::refused(format!("{} changed while it was opened; refused", p.display())));
    }
    Ok(f)
}

fn read_same(p: &Path) -> Result<Vec<u8>, String> {
    cpt_client::files::read_at_most(open_same(p, false)?, 16 << 20).map_err(|e| format!("{}: {e}", p.display()))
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
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        format!("{n}/")
                    } else {
                        n
                    }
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
pub fn main(args: &[&str]) -> Result<(), crate::CptError> {
    let (mut config, mut resume, mut task, mut acp, mut rest) = (None, None, None, false, args);
    loop {
        match rest {
            ["--config", c, tail @ ..] => (config, rest) = (Some(*c), tail),
            ["--resume", r, tail @ ..] => (resume, rest) = (Some(*r), tail),
            ["-p" | "--print", t, tail @ ..] => (task, rest) = (Some(*t), tail),
            ["acp", tail @ ..] => (acp, rest) = (true, tail),
            [] => break,
            _ => return Err(crate::CptError::usage("usage: cpt agent --config <file> [--resume <conversation>] [-p <task> | acp]")),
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
        return Ok(serve_acp(&mut agent)?);
    }
    agent.open(resume)?;
    eprintln!("cpt agent: conversation {}", agent.conversation);
    let result = match task {
        Some(t) => agent.turn(t).map(|a| println!("{a}")),
        None => {
            let mut input = crate::stdio_rpc::Reader::stdin();
            let mut out = Ok(());
            loop {
                eprint!("> ");
                let line = match input.wait() {
                    Ok(l) => String::from_utf8_lossy(&l).into_owned(),
                    Err(crate::stdio_rpc::Failure::Ended) => break,
                    Err(f) => {
                        out = Err(f.input_text());
                        break;
                    }
                };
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
    Ok(result?)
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
    let text = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let sha = crate::audit::sha256_hex(&text);
    let root = crate::find_root(Path::new(&c.dir)).ok_or_else(no)?;
    let index = crate::index::load(&root)?;
    let launch = index.launch(&run)?.filter(|e| e.start["tool"] == "cpt run").ok_or_else(no)?;
    let start = &launch.start;
    let ended = launch.finished.is_some();
    let named = start["files_sha256"]
        .as_object()
        .is_some_and(|m| m.iter().any(|(f, h)| Path::new(f).ends_with(CONFIG_FILE) && f.as_str() == path && h == sha.as_str()));
    if ended || !named || start["agent_home"].as_str() != Some(c.home.as_str()) {
        return Err(no());
    }
    Ok(())
}

/// The Agent Client Protocol on stdio, for `cpt ask`: one session at a time. How its
/// messages are read and written is the adapter crate's (`cpt_adapter::ask_event::acp_server`).
fn serve_acp(agent: &mut Agent) -> Result<(), String> {
    let mut input = crate::stdio_rpc::Reader::stdin();
    let mut out = std::io::stdout();
    let mut send = |v: Value| -> Result<(), String> { writeln!(out, "{v}").and_then(|_| out.flush()).map_err(|e| e.to_string()) };
    loop {
        let line = match input.wait() {
            Ok(l) => String::from_utf8(l).map_err(|_| "standard input is not UTF-8 text".to_owned())?,
            Err(crate::stdio_rpc::Failure::Ended) => break,
            Err(f) => return Err(f.input_text()),
        };
        let Some(acp::Incoming { id, request }) = acp::parse(&line) else { continue };
        let result: Result<Value, String> = match request {
            acp::Request::Initialize => Ok(acp::initialized("cpt-agent", env!("CARGO_PKG_VERSION"), true)),
            acp::Request::NewSession => {
                agent.close("other");
                agent.open(None).map(|_| acp::session_opened(&agent.conversation))
            }
            acp::Request::LoadSession { session } => {
                agent.close("other");
                agent.open(session.as_deref()).map(|_| acp::session_loaded())
            }
            acp::Request::Prompt { session, task } => {
                if session.as_deref() != Some(agent.conversation.as_str()) {
                    Err("no such session".into())
                } else {
                    let session = agent.conversation.clone();
                    let told = &mut |e: AskEvent| {
                        if let Some(u) = acp::update(&session, &e) {
                            let _ = send(u);
                        }
                    };
                    let turned = agent.turn_with(&task, told);
                    turned.and_then(|answer| {
                        if let Some(u) = acp::update(&agent.conversation, &AskEvent::Text(answer)) {
                            send(u)?;
                        }
                        Ok(acp::turn_ended())
                    })
                }
            }
            acp::Request::Cancel => continue,
            acp::Request::Other(method) => Err(format!("{method} is not offered")),
        };
        if let Some(id) = id {
            send(acp::response(&id, result))?;
        }
    }
    agent.close("other");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_mcp_server_of_cpt_agent_stays_in_its_agents_group() {
        use rustix::process::{getpgid, Pid};
        let server = Server::start("s", &json!({ "command": "sleep", "args": ["30"] })).unwrap();
        let pid = Pid::from_raw(server.session.id() as i32).unwrap();
        assert_eq!(getpgid(Some(pid)).unwrap(), getpgid(None).unwrap(), "in the group cpt ask ends as a whole");
    }

    #[test]
    fn a_cut_hook_answer_refuses_even_where_an_error_would_not() {
        let cut = || Ok(Heard { out: "{}".into(), ok: true, cut: true });
        assert!(says(cut(), false).deny.unwrap().contains("cut"), "a cut answer is never read as an allow");
        assert!(says(cut(), true).deny.is_some());
        // A whole answer is read as before; an error refuses only where the hook fails closed.
        assert_eq!(says(Ok(Heard { out: "{}".into(), ok: true, cut: false }), false), HookSays::default());
        assert_eq!(says(Err("no answer".into()), false), HookSays::default());
        assert!(says(Err("no answer".into()), true).deny.is_some());
    }

    #[test]
    fn skills_are_given_whole_until_they_are_too_long() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(skills_of(d.path()), "");
        for (name, body) in [("a-clerk", "Write slips.".to_owned()), ("b-long", "x".repeat(SKILLS_WHOLE)), ("c-check", "Read slips.".to_owned())] {
            let dir = d.path().join(SKILLS).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: About {name}\n---\n{body}\n")).unwrap();
        }
        let said = skills_of(d.path());
        assert!(said.contains("Write slips.") && said.contains("Read slips."), "{said}");
        assert!(!said.contains("xxxx") && said.contains("About b-long\nRead ") && said.contains("b-long"), "{said}");
    }

    #[cfg(unix)]
    #[test]
    fn key_command_is_stopped_at_its_deadline() {
        let sh = |script: &str| key_from("/bin/sh", &["-c".to_owned(), script.to_owned()], Duration::from_millis(300));
        assert_eq!(sh("echo ' sk-test '").unwrap(), "sk-test");
        let started = std::time::Instant::now();
        let e = sh("sleep 30").unwrap_err();
        assert!(e.contains("printed no key within") && e.contains("key_secret"), "{e}");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(sh("echo locked >&2; exit 2").unwrap_err().contains("failed"));
        assert!(sh("true").unwrap_err().contains("printed no key"));
    }

    #[cfg(unix)]
    #[test]
    fn a_hook_that_answers_more_than_it_may_refuses() {
        // Not JSON, so not a deny: read whole or cut, as before, it allowed the call.
        let says = hook(&format!("cat >/dev/null; head -c {} /dev/zero", HOOK_OUTPUT + 1), &json!({}), false);
        assert!(says.deny.as_deref().is_some_and(|r| r.contains("cut")), "{says:?}");
        assert_eq!(hook("cat >/dev/null; echo '{}'", &json!({}), false), HookSays::default());
        // The event reaches it on stdin; a hook that answers with what it read blocks here.
        let says = hook("cat", &json!({ "decision": "block", "reason": "not yet" }), false);
        assert_eq!(says.block.as_deref(), Some("not yet"));
        // What it leaves holding its output is waited for no longer than the grace: then
        // the answer is cut, and refuses.
        let started = std::time::Instant::now();
        let says = hook("cat >/dev/null; echo '{}'; (sleep 30) & exit 0", &json!({}), false);
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(says.deny.as_deref().is_some_and(|r| r.contains("cut")), "{says:?}");
    }
}
