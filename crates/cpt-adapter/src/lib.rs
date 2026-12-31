//! The seam between cpt and the agent programs it runs.
//!
//! cpt decides what a compartment may do; an adapter says how one agent program is made
//! to do exactly that. Everything that differs between Claude Code, Codex and Devin lives
//! behind [`Adapter`]:
//! * [`Adapter::describe`]: the adapter's name, the agent's folder and program, the
//!   settings cpt owns, the launches it refuses ([`Describe`]);
//! * [`Adapter::launch`]: the compartment's rules ([`Rules`], worked out by cpt) in the
//!   agent's own terms: its config files, environment and arguments ([`Launch`]);
//! * [`Adapter::classify`]: what one of its tool calls reaches ([`Reach`]), for the hook;
//! * [`Adapter::render`]: how the hook tells it a call is refused;
//! * [`Adapter::ask`]: how `cpt ask` talks to it, if it can;
//! * [`Adapter::usage`]: the tokens its sessions used, read from the records it keeps in
//!   its own folder ([`Describe::usage`] says where; cpt reads the files);
//! * [`Adapter::hosted`] and [`Adapter::hosted_step`]: the connectors its own sign-in
//!   reaches, if any, and how cpt reads through them (see [`hosted`]).
//!
//! An adapter does no I/O: it reads no file, starts nothing and writes nothing. cpt does
//! those, with what the adapter returns. Everything crossing the seam serializes, so an
//! adapter can also be a WebAssembly module (see [`wire`]): the built-in ones compile to
//! one unchanged.
//!
//! An adapter is still trusted: one that called `read` harmless, or left the sandbox out
//! of a config file, would open the compartment. cpt keeps the decisions (what a path may
//! do, what is recorded), refuses tools no adapter claims, and checks what an adapter
//! returns; the eval suite (`cpt-eval`) is how an adapter earns its place.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub mod ask_event;
pub mod builtin;
pub mod detect;
pub mod driver;
pub use cpt_core::endpoint;
pub mod external_clients;
pub mod hosted;
pub mod llm_api;
pub mod mcp;
pub mod mcp_configs;
pub mod pricing;
pub mod wire;

/// What cpt decides for a hook event that is not a tool call, in the agent-neutral terms
/// of the seam. `StopSession` ends the session because cpt could not check or record it;
/// `TellBeforeStop` keeps it going once so it reads the reason first; `Quiet` answers
/// nothing. How either is said is the adapter's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum HookEventAnswer {
    Quiet,
    StopSession { reason: String },
    TellBeforeStop { reason: String },
}

/// [`HookEventAnswer`] in the hook form the first agents shared. This is only the
/// compatibility fallback for adapters that still translate that form; cpt's hook decides
/// in [`HookEventAnswer`], not in one agent's wire format.
pub fn fallback_event_answer(answer: &HookEventAnswer) -> HookOut {
    match answer {
        HookEventAnswer::Quiet => HookOut::default(),
        HookEventAnswer::StopSession { reason } => claude_stop(reason),
        HookEventAnswer::TellBeforeStop { reason } => claude_block(reason),
    }
}

/// A refusal printed when no adapter is available to say it (the adapter itself failed to
/// load). Most hook-capable agents read this shared form; it is not how cpt represents
/// decisions inside the hook.
pub fn fallback_deny(reason: &str) -> String {
    claude_deny(reason)
}

/// The reason in a refusal of [`fallback_deny`]'s shared form, when it is one.
pub fn fallback_denied_reason(out: &str) -> Option<String> {
    claude_denied_reason(out)
}

/// The `allow` name of WebFetch, WebSearch and their kin.
pub const WEB: &str = "web";
/// The `allow` name of claude.ai's connectors.
pub const CLAUDE_AI: &str = "claude-ai";
/// The `allow` name of the ChatGPT sign-in's connectors (Codex's apps).
pub const CHATGPT: &str = "chatgpt";

/// Whether `note`, a line of [`Launch::notes`], is an adapter's line on the connectors of a
/// sign-in (`claude.ai:  connectors off`). cpt says those once for every sign-in, from the
/// label, so it leaves the adapters' own out.
pub fn sign_in_note(note: &str) -> bool {
    ["claude.ai:", "chatgpt:"].iter().any(|p| note.starts_with(p))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
}

impl std::str::FromStr for Access {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "read" => Ok(Access::Read),
            "write" => Ok(Access::Write),
            _ => Err(format!("access must be 'read' or 'write', not {s:?}")),
        }
    }
}

/// What a session of one compartment may do, as cpt works it out. Paths are absolute.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rules {
    /// Omit native shell and delegation tools where supported. Hooks still enforce access.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_shell: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_subagents: bool,
    pub compartment: String,
    /// The `cpt run` launch.
    pub run: String,
    pub root: String,
    /// The compartment's folder: the session's to read and write.
    pub dir: String,
    /// The agent's own folder (memory, sign-in); `agent_home_forms` adds its resolved path
    /// when a symlink leads elsewhere.
    pub agent_home: String,
    pub agent_home_forms: Vec<String>,
    /// The command the agent runs as its hook (it reads the event on stdin).
    pub hook_command: String,
    /// What a hook started by the agent must have in its environment when the agent does
    /// not pass its own on (to put before `hook_command`).
    pub hook_env: Vec<(String, String)>,
    /// For sandboxes where a more specific path wins: closed places (the whole tree, the
    /// nested compartments, the private places), and the places reopened inside them
    /// (the compartment's folder, common, the agent's own folder).
    pub closed: Vec<String>,
    pub reopened: Vec<String>,
    /// For sandboxes that only hide: every place to hide, item by item, so that nothing
    /// open sits inside it.
    pub hidden: Vec<String>,
    /// Inside the compartment, not written: its label and its fixed areas.
    pub read_only: Vec<String>,
    /// Folders agreements open to the session (for the file tools; never the shell).
    pub granted: Vec<String>,
    /// Closed to the file tools whatever the sandbox says: folders, and single files.
    pub tool_closed_dirs: Vec<String>,
    pub tool_closed_files: Vec<String>,
    /// Hosts shell commands may reach.
    pub hosts: Vec<String>,
    /// The label allows `web` / `claude-ai`.
    pub web: bool,
    pub claude_ai: bool,
    /// The label allows `chatgpt` or `chatgpt:<app>`: Codex's apps (the ChatGPT sign-in's
    /// connectors) stay on, each call judged by the hook.
    #[serde(default)]
    pub chatgpt: bool,
    /// MCP servers to start, by name, `cpt` among them.
    pub servers: Map<String, Value>,
    /// The LLM contract's settings, in the agent's own terms.
    pub llm_settings: Map<String, Value>,
    /// Where cpt keeps files of the launch outside the agent's folder.
    pub run_dir: String,
    /// The model and the reasoning effort the person chose (an effort among
    /// [`Describe::efforts`]); `None`: the agent's own default.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

/// How the agent is started for those rules.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Launch {
    /// Files to write first: (absolute path, text), in the agent's folder or `run_dir`.
    pub files: Vec<(String, String)>,
    /// Environment added to cpt's own (`CPT_SESSION`, `CPT_RUN`, ...) and the contract's.
    pub env: Vec<(String, String)>,
    /// Arguments before the person's.
    pub args: Vec<String>,
    /// Lines for the person, after cpt's own.
    pub notes: Vec<String>,
    /// For `cpt run --print`: the settings and MCP servers as the agent sees them.
    pub settings: Value,
    pub mcp: Value,
}

/// What a tool call reaches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reach", content = "what", rename_all = "snake_case")]
pub enum Reach {
    /// Files, read or written (a relative path is relative to the session's directory).
    Files(Vec<(Access, PathBuf)>),
    /// A connection by its `allow` name (`web`, a connector, `claude-ai`).
    Connection(String),
    /// An MCP call that names its server in its input (`None`: it names none).
    McpServer(Option<String>),
    /// Nothing outside the session (plans, questions, subagents).
    Inside,
    /// The shell, in its sandbox: nothing outside the session either, but a role may go
    /// without it.
    Shell,
    /// Refused, whatever the compartment.
    Refuse(String),
    /// Not a tool this adapter knows: refused, since cpt cannot say where it reaches.
    Unknown,
}

/// What a hook returns to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HookOut {
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub exit: u8,
}

/// Launches an adapter refuses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusals {
    /// First arguments (subcommands) that leave the rules.
    pub subcommands: Vec<String>,
    /// Options that leave the rules (before a `--`), also as `--opt=value`.
    pub flags: Vec<String>,
    /// Subcommands only `cpt ask` may start.
    pub ask_only: Vec<String>,
    /// Files the agent reads from the working directory up whose settings sit above
    /// cpt's (relative paths): their presence between the working directory and the root
    /// stops a launch.
    pub project_files: Vec<String>,
    /// Why, for the person.
    pub why: String,
}

/// How `cpt ask` talks to an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AskProtocol {
    /// Claude Code's `--input-format stream-json`.
    ClaudeStreamJson,
    /// The Agent Client Protocol (JSON-RPC on stdio): `session/new` or `session/load`,
    /// then `session/prompt` per turn. The client serves no files and no terminal.
    Acp,
    /// Codex's `app-server` JSON-RPC.
    CodexAppServer,
}

/// What an adapter is, before any launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Describe {
    /// The adapter either never delegates natively or honours Rules::no_subagents.
    /// Old modules do not promise this.
    #[serde(default)]
    pub can_disable_subagents: bool,
    /// An endpoint rather than this agent decides whether reasoning hints are accepted.
    #[serde(default)]
    pub explicit_effort_only: bool,
    /// Its name: the built-in `allow` name, and `cpt hook <name>`.
    pub name: String,
    /// The agent as the person knows it.
    pub display: String,
    /// The agent's folder is `<state>/agents/<compartment><suffix>`. Compartment ids have
    /// no dots, so a suffix that starts with one never names another compartment.
    pub home_suffix: String,
    /// The program, unless the variable `program_var` names another.
    pub program: String,
    pub program_var: String,
    /// Settings an LLM contract may not set: cpt owns them.
    pub reserved_settings: Vec<String>,
    pub refusals: Refusals,
    /// The variable that names the session's directory when the hook payload does not.
    pub cwd_env: Option<String>,
    /// The reasoning efforts the agent takes, lowest first; empty: it takes none.
    #[serde(default)]
    pub efforts: Vec<String>,
    /// Where the agent records what its sessions used, in its own folder.
    #[serde(default)]
    pub usage: Vec<UsageSource>,
    /// Files in the agent's folder that the agent reads as settings (hooks, permissions,
    /// plugins), relative to it; a trailing `/` names a folder. Sessions may not write
    /// them, nor the files cpt writes at launch: a session must not loosen its own rules.
    #[serde(default)]
    pub protected: Vec<String>,
    /// Folders in the agent's folder where it reads the person's own skills (`skills/`),
    /// relative to it. cpt copies the person's shared skills into each, read only for
    /// sessions. Empty: the agent reads none, and none are copied.
    #[serde(default)]
    pub skills: Vec<String>,
    /// The agent's own shell is not one cpt can write the rules of (it may leave the
    /// compartment, or cannot be told what to close): cpt refuses its shell tools and gives
    /// it a shell run in cpt's box instead. False: its own shell stays, and no second one.
    #[serde(default)]
    pub shell_mediated: bool,
    /// The arguments that make the program say it runs (`--version`), for `cpt llms`; empty:
    /// cpt does not look for it.
    #[serde(default)]
    pub probe: Vec<String>,
    /// Prefixes of the variables the agent's own sessions set (their ids, sockets, settings):
    /// no agent cpt starts inherits them from the shell, so a session started from one of
    /// the agent's does not reach back into it.
    #[serde(default)]
    pub own_env: Vec<String>,
    /// The arguments that run one prompt to the end without a terminal and print the
    /// answer (as plain text, or JSON with the answer in `result`); `{prompt}` stands for
    /// the prompt. Empty: the agent has no such run (the eval suite cannot drive it).
    #[serde(default)]
    pub headless: Vec<String>,
    /// Prefixes of the variables that carry the credentials and settings of the LLMs the
    /// agent reaches (API keys, cloud profiles): no agent cpt starts inherits them from the
    /// shell; an LLM contract sets what its sessions need in `env`.
    #[serde(default)]
    pub credentials: Vec<String>,
    /// The agent signs in by itself (an account kept in its own folder, one per
    /// compartment): its name alone is an LLM a label may allow, with no connection. False:
    /// a connection must say how it reaches its LLM (the API agent's key).
    #[serde(default)]
    pub sign_in: bool,
    /// First arguments that manage the agent's account (`auth`, as in `claude auth login`):
    /// the program does that and exits, no session starts, and none of its hooks run. cpt
    /// records such a launch as ended, not aborted. Empty: every launch is a session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub account_commands: Vec<String>,
    /// Files the agent loads into a session by itself, without a tool call (its instructions,
    /// rules, skills, subagents, commands): a name found in any folder, or (with a `/`) a path
    /// relative to one; a folder stands for every file in it. cpt tags a session with what
    /// they carry and refuses a start where one leads to another compartment. The core looks
    /// for every built-in adapter's, whichever agent runs.
    #[serde(default)]
    pub instructions: Vec<String>,
    /// Context windows of the models the agent's maker publishes, for `cpt context` and
    /// `cpt models`; `<config>/models.toml` overrides them.
    #[serde(default)]
    pub model_limits: Vec<ModelLimit>,
    /// Where the agent loads MCP servers from besides cpt's. `None`: the adapter does not
    /// say (a module built before cpt asked), and cpt refuses to launch it.
    #[serde(default)]
    pub mcp: Option<McpLoading>,
    /// Where the agent keeps its memory and its sessions' records (transcripts), relative to
    /// its folder; a trailing `/` names a folder. A backup place that says `memory = true`
    /// takes these, and nothing else of the folder: never its sign-ins. Empty: nothing of
    /// the agent's folder is backed up.
    #[serde(default)]
    pub memory: Vec<String>,
    /// The setting of an LLM contract that holds the address the agent sends its calls to
    /// (the API agent's `url`). `None`: no setting says where the calls go.
    #[serde(default)]
    pub endpoint_setting: Option<String>,
    /// Where the agent keeps its own sign-in and settings in the person's home, outside cpt
    /// (`.claude/`, `.claude.json`), relative to the home; a trailing `/` names a folder. No
    /// session reads them, whichever agent it runs: the core closes every built-in
    /// adapter's. Empty: the agent keeps nothing there.
    #[serde(default)]
    pub home_private: Vec<String>,
}

/// A model's context window, as its maker publishes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelLimit {
    /// The model's id, without a cloud's prefix, a date or a version suffix.
    pub model: String,
    /// Tokens the model takes in.
    pub context: u64,
    /// Tokens it writes at most.
    #[serde(default)]
    pub output: Option<u64>,
    /// How the maker places it: one of [`TIERS`] (a face shows "fast / balanced / deep"
    /// before ids). `None`: the adapter does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// Standard API rates in billionths of a US dollar per token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<pricing::ListPrice>,
}

/// The tiers a model may be placed in, fastest first.
pub const TIERS: &[&str] = &["fast", "balanced", "deep"];

/// Where an agent loads MCP servers from besides the configuration cpt gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpLoading {
    /// Files the agent loads servers from, looked for in the working directory and every
    /// folder above it up to `/`, unless the launch has `strict_arg`.
    #[serde(default)]
    pub project_files: Vec<String>,
    /// The argument by which a launch adds cpt's MCP configuration; the agent then also
    /// starts the servers of its own folder, unless the launch has `strict_arg`. `None`: cpt's
    /// servers reach the agent another way (its folder's settings, written by cpt).
    #[serde(default)]
    pub config_arg: Option<String>,
    /// The argument that makes the agent load cpt's configuration alone. `None`: it has none.
    #[serde(default)]
    pub strict_arg: Option<String>,
}

impl McpLoading {
    /// Whether a launch with `args` loads MCP servers besides cpt's: it is not strict, and it
    /// adds cpt's configuration by argument or the agent reads project files. cpt then
    /// checks that none are defined.
    pub fn loads_others(&self, args: &[String]) -> bool {
        let has = |a: &Option<String>| a.as_ref().is_some_and(|a| args.iter().any(|x| x == a));
        !has(&self.strict_arg) && (has(&self.config_arg) || !self.project_files.is_empty())
    }
}

impl Rules {
    /// Opens the connectors of the sign-ins whose kinds (`claude-ai`, `chatgpt`) the label
    /// allows, whole or one of them; the rest stay off.
    pub fn allow_sign_ins(&mut self, kinds: &[String]) {
        self.claude_ai = kinds.iter().any(|k| k == CLAUDE_AI);
        self.chatgpt = kinds.iter().any(|k| k == CHATGPT);
    }
}

impl Describe {
    /// [`Describe::headless`] for `prompt`, `None` when the agent has none.
    pub fn headless_args(&self, prompt: &str) -> Option<Vec<String>> {
        (!self.headless.is_empty()).then(|| self.headless.iter().map(|a| if a == "{prompt}" { prompt.to_owned() } else { a.clone() }).collect())
    }
}

/// Records of use the agent keeps: files matching `glob` (relative to the agent's
/// folder; `*` within a name, `**` for any folders), read line by line, or, with `sqlite`,
/// SQLite databases read with that query (one text column per row). cpt reads them; the
/// adapter reads the lines (see [`Adapter::usage`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSource {
    pub glob: String,
    #[serde(default)]
    pub sqlite: Option<String>,
}

/// Whether `path` (split at `/`) matches a [`UsageSource::glob`] split the same way: `**`
/// for any folders, `*` within a name.
pub fn usage_glob(p: &[&str], path: &[&str]) -> bool {
    match (p.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => usage_glob(&p[1..], path) || (!path.is_empty() && usage_glob(p, &path[1..])),
        (Some(a), Some(b)) => name_glob(a.as_bytes(), b.as_bytes()) && usage_glob(&p[1..], &path[1..]),
        _ => false,
    }
}

fn name_glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => name_glob(&p[1..], s) || (!s.is_empty() && name_glob(p, &s[1..])),
        (Some(a), Some(b)) if a == b => name_glob(&p[1..], &s[1..]),
        _ => false,
    }
}

/// Tokens of one model call (or, `cumulative`, a conversation's running total so far).
/// Token buckets are disjoint: `input` is the input not read from or written to a cache.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// The agent's conversation id (what its hooks call `session_id`).
    #[serde(default)]
    pub conversation: Option<String>,
    /// The same call recorded twice has the same id; cpt keeps the last.
    #[serde(default)]
    pub id: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    pub time: Option<i64>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub cache_read: u64,
    /// Cache writes kept five minutes, and an hour.
    #[serde(default)]
    pub cache_write: u64,
    #[serde(default)]
    pub cache_write_1h: u64,
    /// Web searches the call made (priced apart from tokens).
    #[serde(default)]
    pub web_searches: u64,
    /// How the call ran, where that changes its price: Claude's `speed` (`fast`), Grok's
    /// Priority Processing (`priority`), and `inference_geo` / region (`us`).
    #[serde(default)]
    pub speed: Option<String>,
    #[serde(default)]
    pub geo: Option<String>,
    /// The call used a Batch API (Grok: 20% off token rates when recorded).
    #[serde(default)]
    pub batch: bool,
    /// A running total of the conversation, not one call's.
    #[serde(default)]
    pub cumulative: bool,
    /// The `cpt run` launch that made the call, when the agent knows it: a launch counts
    /// only its own calls, however close in time another launch of the conversation is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

/// A turn the agent's plan refused because its usage limit is reached, as the adapter read
/// it in the agent's own words ([`Adapter::usage_limit`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimit {
    /// The time of day (hour 0 to 23, minute) at which it says the limit ends, when it
    /// names one. An adapter sees no clock: cpt works out which day that is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets: Option<(u8, u8)>,
}

/// One credential file to expose read-only inside an isolated media job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaAuthFile {
    /// Path relative to the compartment's agent home (`<state>/agents/<id><suffix>`).
    pub source: &'static str,
    /// Path relative to the job's fresh home (`$<home_var>`).
    pub target: &'static str,
    /// When true, link only if present.
    pub optional: bool,
}

/// One static file written inside the job's fresh home (`$<home_var>`) before launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFile {
    /// Path relative to `$<home_var>`.
    pub path: String,
    pub content: String,
}

/// A single media-only invocation in a fresh home. The host owns the prompt,
/// credential isolation, sandbox, timeout and validation of the output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaJob {
    /// Whether this job accepts a normalized `reference.png` in the job's work directory.
    pub accepts_reference: bool,
    /// Arguments inserted at `{reference}` when the caller supplies a normalized PNG.
    pub reference_args: &'static [&'static str],
    pub home_var: &'static str,
    /// Extra environment variables for the isolated media job.
    pub env: &'static [(&'static str, &'static str)],
    /// Alternative credential sets (first set whose required files all exist wins).
    pub auth_sets: &'static [&'static [MediaAuthFile]],
    /// Config/hook files written under `$<home_var>` before execution (`{hook}` is substituted).
    pub files: Vec<MediaFile>,
    /// Subdirectories under `$<home_var>` searched for generated media in addition to `work/`.
    pub output_dirs: &'static [&'static str],
    pub args: &'static [&'static str],
    pub tool: &'static str,
}

pub trait Adapter: Send + Sync + std::fmt::Debug {
    fn media_job(&self, _output: &str) -> Option<MediaJob> {
        None
    }
    /// Decide one PreToolUse hook payload inside an isolated media job.
    /// `None` allows the call; `Some(reason)` denies it (fail-closed by default).
    fn check_media_tool(&self, _payload: &Value) -> Option<String> {
        Some("tool is not allowed in an isolated media job".into())
    }
    fn describe(&self) -> Describe;
    fn launch(&self, rules: &Rules) -> Result<Launch, String>;
    /// What a tool call reaches. `cwd` is the session's directory.
    fn classify(&self, tool: &str, input: &Value, cwd: &Path) -> Result<Reach, String>;
    /// Puts a hook's payload in the terms cpt reads (the event's name, `cwd`, a tool's name
    /// and input as objects), whatever the agent named them. cpt applies it once to each
    /// payload; nothing by default.
    fn translate_hook(&self, _payload: &mut Value) {}
    /// The hook's answer: `None` lets the call go on, `Some(reason)` refuses it.
    fn render(&self, deny: Option<&str>) -> HookOut;
    /// The hook's answer to a call that cpt's settings alone decide and have allowed (a
    /// connector of the agent's own sign-in, which no bridge of cpt's stands before): the
    /// call goes on without the agent's own question. Said for that one call, never as a
    /// standing rule, so a hook that fails or is late lets nothing through. `None` (the
    /// default): the agent has no such answer; cpt then gives [`Adapter::render`] with
    /// `None`, and the agent's own permission flow goes on.
    fn render_allow(&self, _reason: &str) -> Option<HookOut> {
        None
    }
    /// The hook's answer to an event that is not a tool call, in the agent's terms.
    /// `event` is the name [`Adapter::translate_hook`] gave it; `answer` is cpt's semantic
    /// decision. The default keeps the older seam working: it writes the answer in the
    /// shared legacy form and lets [`Adapter::translate_answer`] translate that. An adapter
    /// should override this when its agent has a native form for the answer.
    fn render_event(&self, event: &str, answer: &HookEventAnswer) -> HookOut {
        let mut out = fallback_event_answer(answer);
        self.translate_answer(event, &mut out);
        out
    }
    /// Puts an answer written in the shared legacy event form into the agent's terms.
    /// Kept for adapters built before [`Adapter::render_event`]; new adapters normally
    /// override `render_event` instead. Nothing by default.
    fn translate_answer(&self, _event: &str, _out: &mut HookOut) {}
    /// Arguments that start the agent for `cpt ask`, and how to talk to it then.
    fn ask(&self, _resume: Option<&str>) -> Option<(Vec<String>, AskProtocol)> {
        None
    }
    /// The use recorded in `records`: the lines (or rows) of one file of `usage[source]`,
    /// `file` its path relative to the agent's folder.
    fn usage(&self, _source: usize, _file: &str, _records: &[String]) -> Result<Vec<Usage>, String> {
        Ok(Vec::new())
    }
    /// Hidden runtime directory regenerated by the agent inside its skills folder.
    /// Move it outside discovery before installing managed skills. Never trust its contents.
    fn generated_skill_dir(&self) -> Option<&'static str> {
        None
    }
    /// A `cpt ask` turn failed with `error` (the agent's own words): the same said so a
    /// person knows what fixes it (a missing sign-in, say), or `None` to leave it as it is.
    fn explain_failure(&self, _error: &str) -> Option<String> {
        None
    }
    /// A `cpt ask` turn failed with `error` (the agent's own words): whether that is the
    /// plan's usage limit, and when it says the limit ends. Such a turn did no work and
    /// asking again before then does none either, so cpt waits instead of counting a
    /// failure. `None` (the default): not a usage limit.
    fn usage_limit(&self, _error: &str) -> Option<UsageLimit> {
        None
    }
    /// A tool's answer the agent did not pass on because it was too large, but saved to a
    /// file and named in `text` (its note in place of the answer): that file's path, or
    /// `None`. cpt reads the file back only inside the agent's own folder that cpt made.
    fn spilled_result(&self, _text: &str) -> Option<String> {
        None
    }
    /// Where the program installs itself when it is not on PATH (a daemon's PATH is short):
    /// absolute, or `~/` for the person's home. Looked at after PATH, in order.
    fn install_paths(&self) -> Vec<String> {
        Vec::new()
    }
    /// The connectors the agent's own sign-in reaches, hosted by its vendor, if cpt can
    /// read through them.
    fn hosted(&self) -> Option<hosted::Hosted> {
        None
    }
    /// The next step of `op`, given what each step before it brought back (`so_far`, in
    /// order). `run_dir` is the empty folder the program runs in.
    fn hosted_step(&self, _op: &hosted::Op, _so_far: &[Value], _run_dir: &str) -> Result<hosted::Step, String> {
        Err("this agent's sign-in reaches no connectors cpt can use".into())
    }
    /// The `allow` name of the connector a person or a session named `wanted`, before the
    /// program is asked (a label is checked first).
    fn hosted_allow(&self, wanted: &str) -> Option<String> {
        let kind = self.hosted()?.kind;
        let w = wanted.trim();
        Some(format!("{kind}:{}", w.strip_prefix(&format!("{kind}:")).unwrap_or(w)))
    }
    /// Whether the sign-in's file `name` (one of [`hosted::Hosted::guard`]; `path` where it
    /// is, `home` the sign-in's folder), with `text`, lets cpt start the program: the
    /// reason if not.
    fn hosted_guard(&self, _name: &str, _path: &str, _home: &str, _text: &str) -> Option<String> {
        None
    }
    /// The signs that this machine can reach an LLM the agent runs (a key in the
    /// environment, a cloud profile, a server on localhost), and the connection to suggest
    /// for each; `cpt llms` looks for them. None by default.
    fn detect(&self) -> Vec<detect::Sign> {
        Vec::new()
    }
    /// The program's own version line (`probe`, usually `--version`). `Err` when that
    /// program is not the one this adapter holds to the compartment's rules (a binary that
    /// changed its name, or a channel that speaks another agent's settings). The default
    /// accepts any line.
    fn program_version(&self, _line: &str) -> Result<(), String> {
        Ok(())
    }
}

// ---- helpers for adapters ------------------------------------------------------------------

/// Strings, owned.
pub fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

/// The directory a glob pattern can reach: its components before the first wildcard.
pub fn static_prefix(base: &Path, pattern: &str) -> PathBuf {
    let mut out = if Path::new(pattern).is_absolute() { PathBuf::from("/") } else { base.to_path_buf() };
    for part in pattern.split('/').filter(|p| !p.is_empty()) {
        if part.contains(['*', '?', '[', '{']) {
            break;
        }
        out.push(part);
    }
    out
}

/// The first non-empty string among `keys` of a tool input, as a path.
pub fn path_in(input: &Value, keys: &[&str]) -> Option<PathBuf> {
    keys.iter().find_map(|k| input[*k].as_str().filter(|s| !s.is_empty()).map(PathBuf::from))
}

/// A Glob-like call: its base and, when the pattern climbs out of it, where it climbs to.
pub fn glob_reach(base: PathBuf, pattern: Option<&str>) -> Reach {
    let mut c = vec![(Access::Read, base.clone())];
    if let Some(p) = pattern {
        // A pattern may itself climb out of the base (`../other/**` or an absolute path).
        c.push((Access::Read, static_prefix(&base, p)));
    }
    Reach::Files(c)
}

/// The JSON a Claude-style hook prints to refuse a call.
pub fn claude_deny(reason: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    })
    .to_string()
}

/// The JSON a Claude-style hook prints to let one call go on without the agent's own
/// question (see [`Adapter::render_allow`]).
pub fn claude_allow(reason: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "permissionDecisionReason": reason,
        }
    })
    .to_string()
}

/// The reason of a refusal [`claude_deny`] wrote; `None` for any other answer.
pub fn claude_denied_reason(out: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(out).ok()?;
    let h = &v["hookSpecificOutput"];
    (h["permissionDecision"] == "deny").then(|| h["permissionDecisionReason"].as_str().unwrap_or("refused").to_owned())
}

/// cpt's answer that stops the session (at `SessionStart`, or after a shell command it
/// could not record), in Claude Code's terms: `{"continue": false, "stopReason"}`, with
/// `why` on stderr. [`Adapter::translate_answer`] puts it in the agent's.
pub fn claude_stop(why: &str) -> HookOut {
    let stop = serde_json::json!({ "continue": false, "stopReason": format!("cpt stopped this session: {why}") });
    HookOut { stdout: Some(stop.to_string()), stderr: Some(why.to_owned()), exit: 0 }
}

/// cpt's answer at `Stop` that keeps the session going to tell it `reason` first, in
/// Claude Code's terms: `{"decision": "block", "reason"}`. [`Adapter::translate_answer`]
/// puts it in the agent's.
pub fn claude_block(reason: &str) -> HookOut {
    HookOut { stdout: Some(serde_json::json!({ "decision": "block", "reason": reason }).to_string()), stderr: None, exit: 0 }
}

/// `mcp__<server>__<tool>`: the server.
pub fn mcp_server_of(tool: &str) -> Option<&str> {
    tool.strip_prefix("mcp__").map(|t| t.split("__").next().unwrap_or_default())
}

/// `mcp__<server>__<tool>`: the tool's own name, all that follows the server. A name may hold
/// `__` itself: `send__get_x` is that tool, not `get_x`.
pub fn mcp_tool_of(tool: &str) -> Option<&str> {
    tool.strip_prefix("mcp__").and_then(|t| t.split_once("__")).map(|(_, own)| own)
}

pub use builtin::codex::patch_files;

/// Unix seconds of an RFC 3339 time (`2026-12-05T12:34:56.789Z`, or with an offset).
pub fn unix_of_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let days = cpt_core::clock::days_of(s.get(0..10)?)?;
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest.as_bytes() {
        b"Z" | b"z" | b"" => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] if h1.is_ascii_digit() && h2.is_ascii_digit() && m1.is_ascii_digit() && m2.is_ascii_digit() => {
            let v = rest[1..3].parse::<i64>().ok()? * 3600 + rest[4..6].parse::<i64>().ok()? * 60;
            if *sign == b'+' {
                v
            } else {
                -v
            }
        }
        _ => return None,
    };
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - offset)
}

/// A non-negative integer in a JSON value.
pub fn tokens(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// JSON for a file cpt writes: pretty, with every object's keys in sorted order, whatever
/// order the value was built in (a dependency can turn on serde_json's preserve_order; the
/// built-in adapters and their WebAssembly builds must write the same bytes).
pub fn pretty(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(&sorted(v)).unwrap_or_default()
}

/// `v` with every object's keys in sorted order, as [`pretty`] writes them: what is hashed
/// must not depend on the order a caller gave them in.
pub fn sorted(v: &serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            serde_json::Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
        }
        serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(sorted).collect()),
        x => x.clone(),
    }
}

#[cfg(test)]
mod usage_glob_tests {
    use super::usage_glob;

    #[test]
    fn globs() {
        let g = |p: &str, s: &str| usage_glob(&p.split('/').collect::<Vec<_>>(), &s.split('/').collect::<Vec<_>>());
        assert!(g("projects/**/*.jsonl", "projects/a/b.jsonl"));
        assert!(g("projects/**/*.jsonl", "projects/a/b/subagents/c.jsonl"));
        assert!(!g("projects/**/*.jsonl", "projects/a/b.json"));
        assert!(!g("projects/**/*.jsonl", "other/a/b.jsonl"));
        assert!(g("data/devin/cli/sessions.db", "data/devin/cli/sessions.db"));
        assert!(!g("data/devin/cli/sessions.db", "data/devin/cli/sessions.db-wal"));
    }

    #[test]
    fn rfc3339_rejects_multibyte_utf8_offset_without_panicking() {
        assert_eq!(super::unix_of_rfc3339("2026-01-01T00:00:00+aéé"), None);
        assert_eq!(super::unix_of_rfc3339("2026-12-04T15:34:56+09:00"), Some(1_796_366_096));
    }
}
