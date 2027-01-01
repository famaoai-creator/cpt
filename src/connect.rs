//! Connections: every place a compartment's data may go outside its folder, by name.
//!
//! A label lists the names it allows (`allow = [...]`); the operator's `connections.toml`
//! says what each name is and how to reach it. A name a label allows but nobody defines is
//! an error, so a typo never opens anything.
//!
//! ```toml
//! # ~/.config/cpt/connections.toml
//! [a-bedrock]                      # an LLM contract: compartment A's own AWS account
//! kind = "llm"
//! env = { CLAUDE_CODE_USE_BEDROCK = "1", AWS_PROFILE = "company-a" }
//!
//! [a-azure-openai]                 # an LLM run by Codex instead of Claude Code
//! kind = "llm"
//! agent = "codex"
//! settings = { model_provider = "azure" }   # Codex config.toml keys
//! model = "gpt-6-sol"                       # the default (cpt run --model picks another)
//! models = ["gpt-6-sol", "gpt-6-luna"]      # the only ones this contract may use
//! effort = "medium"                         # cpt run --effort; the agent says which exist
//!
//! [b-gemini]                       # an agent cpt has no adapter for built in: a
//! kind = "llm"                     # WebAssembly adapter, pinned by its hash
//! adapter = "adapters/gemini.wasm"   # relative to this folder
//! adapter_sha256 = "<64 hex digits>"
//!
//! [gmail]                          # a connector (an MCP server), started per compartment
//! kind = "connector"
//! command = "npx"
//! args = ["-y", "@example/gmail-mcp"]
//! env = { GMAIL_CREDENTIALS = "{secrets}/gmail.json" }   # {secrets} = <config>/secrets/<compartment>
//!
//! [b-browser]                      # a connector that reaches only its hosts, through
//! kind = "connector"               # cpt's door ({proxy}); {work} = <compartment>/work/b-browser
//! command = "npx"
//! args = ["@playwright/mcp", "--user-data-dir", "{secrets}/browser-profile", "--output-dir", "{work}", "--proxy-server", "{proxy}"]
//! hosts = ["example.co.jp"]
//!
//! [cloud-ocr]                      # a perception engine that sends data off this machine
//! kind = "engine"
//! verb = "read"
//! exts = ["png", "jpg"]
//! command = ["my-ocr", "{in}"]
//!
//! [moka]                           # a destination only: an external agent that receives
//! kind = "external"                # data through a grant; cpt starts nothing for it
//! ```
//!
//! Names that need no definition:
//! * `claude`: Claude Code's own sign-in. Each compartment has its own config folder, so
//!   this is the account signed in for that compartment.
//! * `codex`: the same for Codex (its own `CODEX_HOME` per compartment).
//! * `devin`: the same for Devin CLI (its own config and data folders per compartment).
//! * `claude-ai`: the connectors of that claude.ai account.
//! * `web`: WebFetch and WebSearch.
//! * a name with a dot (`github.com`, `*.example.co.jp`): a host shell commands may reach.
//!
//! The built-in perception engines run on this machine and need no name.

use crate::label::{CompartmentId, Label};
use crate::perceive::Engine;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONNECTIONS_FILE: &str = "connections.toml";
pub const SECRETS_DIR: &str = "secrets";
pub const WEB: &str = "web";

/// The LLMs a label may allow with no connection defined: the built-in adapters whose
/// agent signs in by itself ([`crate::adapter::Describe::sign_in`]), each by its name.
pub fn built_in_llms() -> Vec<&'static str> {
    crate::adapter::builtin_names().iter().copied().filter(|n| crate::adapter::by_name(n).is_some_and(|a| a.describe().sign_in)).collect()
}

/// The names cpt gives a meaning of its own, besides the sign-ins' connectors: the built-in
/// LLMs, the web and cpt itself.
pub fn built_in_names() -> Vec<&'static str> {
    built_in_llms().into_iter().chain([WEB, "cpt"]).collect()
}

/// Whether cpt gives `name` a meaning of its own, so nothing else may take it: a built-in
/// name, or a sign-in's connectors (`claude-ai`, `chatgpt`, or one of them, `claude-ai:Gmail`).
/// The one answer for connections, suggested servers and loaded adapters, so a sign-in a
/// built-in adapter adds is reserved everywhere at once.
pub fn reserved(name: &str) -> bool {
    built_in_names().contains(&name) || crate::hosted::kind_of(name).is_some()
}

/// The agent program `cpt run` starts for an LLM: a built-in adapter's, by the adapter's
/// name (`agent = "codex"` in `connections.toml`; the set is the adapters'), or the
/// agent of a WebAssembly adapter the connection pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Builtin(&'static str),
    Wasm,
}

impl Default for Agent {
    /// The adapters' default ([`cpt_adapter::builtin::DEFAULT`]).
    fn default() -> Self {
        Agent::Builtin(cpt_adapter::builtin::DEFAULT)
    }
}

impl Agent {
    /// The agent of the built-in adapter `name` (or `wasm`); `None` for a name no adapter has.
    pub fn named(name: &str) -> Option<Agent> {
        if name == "wasm" {
            return Some(Agent::Wasm);
        }
        crate::adapter::builtin_names().iter().find(|n| **n == name).map(|n| Agent::Builtin(n))
    }

    /// The adapter's name, or `wasm`.
    pub fn name(&self) -> &'static str {
        match self {
            Agent::Builtin(n) => n,
            Agent::Wasm => "wasm",
        }
    }
}

impl serde::Serialize for Agent {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> serde::Deserialize<'de> for Agent {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Agent::named(&name).ok_or_else(|| {
            serde::de::Error::custom(format!("unknown agent {name:?}: one of {} (or adapter = \"<module>.wasm\")", crate::adapter::builtin_names().join(", ")))
        })
    }
}

impl std::fmt::Display for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match crate::adapter::for_agent(*self) {
            Some(a) => f.write_str(&a.describe().display),
            None => f.write_str("a WebAssembly adapter's agent"),
        }
    }
}

/// What a name is.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// An LLM contract: the agent that runs it, its environment, and its settings (Claude
    /// Code's settings, or Codex's `config.toml` keys).
    Llm {
        agent: Agent,
        env: BTreeMap<String, String>,
        settings: Map<String, Value>,
        wasm: Option<WasmRef>,
        choice: Choice,
        contract: Contract,
    },
    /// An MCP server definition, as in Claude Code's `mcpServers`.
    Connector(Map<String, Value>),
    /// A perception engine (see [`crate::perceive`]).
    Engine(Engine),
    Web,
    /// Connectors an agent's own sign-in reaches, by their kind (`claude-ai`, `chatgpt`): all
    /// of them, or one (`claude-ai:Gmail`). The kinds are the adapters' ([`crate::hosted`]).
    Hosted(String),
    Host,
    /// A destination only (`kind = "external"`): an external agent or service that may
    /// receive a compartment's data (through an external MCP grant, say) but that cpt
    /// never starts, asks, or delegates to. Declaring it lets a label allow the name
    /// without the name having to be an LLM, a connector, or an engine.
    External,
}

/// Why a name in a label's allow does not resolve.
enum NotAllowed {
    /// Nobody defines it.
    Undefined,
    /// It is the person's own (`personal = true`) and the label is not the personal one.
    Personal,
}

#[derive(Debug, Clone, Default)]
pub struct Connections {
    pub defs: BTreeMap<String, Kind>,
    /// Command connectors explicitly available for external, stateful reads.
    pub external_session: std::collections::BTreeSet<String>,
    /// Seconds cpt's own call waits for a tool's answer, where a command connector says so
    /// (`answer_within = "25m"`); else [`cpt_services::act::ANSWER_WAIT`].
    pub answer_within: BTreeMap<String, u64>,
    /// Connectors that are the person's own (`personal = true`: a browser with the person's
    /// sign-ins, a device): only the personal compartment (`self`) may allow them; what they
    /// bring in is routed on from there.
    pub personal: std::collections::BTreeSet<String>,
    /// The tools of each connection a session may call itself: those that only read
    /// (patterns of the tool's own name, `*` at the end or the start). Every other tool of a
    /// connector may change something outside, so a session writes an envelope instead
    /// (`send`). From a connector's `reads`, and from `[reads]` for the built-in sign-ins'
    /// connectors (`"claude-ai:Gmail" = ["search_*", "read_*"]`).
    pub reads: BTreeMap<String, Vec<String>>,
    /// The tools of each connector that may change something outside, and how much
    /// (`effects = { "create_*" = "reversible", "merge_pull_request" = "irreversible" }`):
    /// a session's call of one passes cpt's decision on writes (see [`crate::act`]). A tool
    /// in neither `reads` nor `effects` is refused.
    pub effects: BTreeMap<String, BTreeMap<String, crate::act::Effect>>,
    /// Of those, the tools that spend, and where their arguments say how much
    /// (`spend = { pay = { amount = "total", currency = "currency", to = "items.payee" } }`):
    /// only a rule with a limit decides one (see [`crate::spend`]).
    pub spend: BTreeMap<String, BTreeMap<String, crate::spend::Declared>>,
    /// Of those, the tools only one extension asks for (`asked_by = { pay = "payment" }`): no
    /// session, matter or other program gets one made (see [`crate::act::terms`]).
    pub asked_by: BTreeMap<String, BTreeMap<String, String>>,
    /// The tools of a sign-in's connectors a person keeps deciding (`[confirm]`, patterns as
    /// in `reads`: `"claude-ai:Gmail" = ["get_*"]`, `"claude-ai" = ["*"]`). Such a connector
    /// passes no bridge of cpt's, so the hook alone decides its calls; for a tool named here
    /// the hook, having judged the call, leaves the agent's own question in place instead of
    /// answering for the person (see [`crate::hook`]). It only narrows: a call the rules
    /// refuse stays refused.
    pub confirm: BTreeMap<String, Vec<String>>,
    /// Where the person gets each secret (`[secret_help.<name>]`, see [`crate::secret_help`]).
    pub secret_help: BTreeMap<String, crate::secret_help::SecretHelp>,
}

/// A table of tool patterns per connection at the top of connections.toml (`reads`,
/// `confirm`), taken out of `table`.
fn tool_patterns(table: &mut toml::Table, key: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut out = BTreeMap::new();
    if let Some(r) = table.remove(key) {
        let toml::Value::Table(r) = r else { return Err(format!("{key} is a table of tool patterns per connection")) };
        for (k, v) in r {
            let list: Vec<String> = v.try_into().map_err(|_| format!("{key}.{k}: a list of tool names or patterns"))?;
            check_patterns(&format!("{key}.{k}"), &list)?;
            out.insert(k, list);
        }
    }
    Ok(out)
}

/// The patterns `table` (a launch's `reads` or `confirm`, as JSON) holds for the connection
/// `name`: its own, and those of its kind (`claude-ai` for `claude-ai:Gmail`).
pub fn patterns_of(table: &Value, name: &str) -> Vec<String> {
    [name, name.split(':').next().unwrap_or(name)]
        .iter()
        .flat_map(|n| table[*n].as_array().cloned().unwrap_or_default())
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect()
}

/// Whether the tool `tool` (its own name) is among `patterns` ([`cpt_core::pattern`]: a
/// name, `*`, `<start>*` or `*<end>`; anything else takes nothing).
pub fn reads_tool(patterns: &[String], tool: &str) -> bool {
    cpt_core::pattern::any_matches(patterns, tool)
}

/// Refuses a tool pattern of `key` that is none ([`cpt_core::pattern::Pattern::parse`]).
fn check_patterns<'a>(key: &str, patterns: impl IntoIterator<Item = &'a String>) -> Result<(), String> {
    for p in patterns {
        cpt_core::pattern::Pattern::parse(p).map_err(|e| format!("{key} has {p:?}: {e}"))?;
    }
    Ok(())
}

/// A WebAssembly adapter: its module (relative to cpt's config folder) and the module's
/// sha256, without which it is not loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmRef {
    pub path: String,
    pub sha256: String,
}

/// How long the service behind an LLM contract may keep what it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Retention {
    /// Nothing is kept once the answer is back (a zero-retention contract, a server of
    /// this machine or the compartment's own account with retention off).
    None,
    /// Kept for the session (or a short window the provider documents).
    Session,
    /// Kept past the session: a memory, a history the service holds (AgentCore Memory,
    /// say, which can keep summaries for years). Data with a keeping period of its own
    /// does not belong here.
    Persistent,
}

impl std::fmt::Display for Retention {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Retention::None => "none",
            Retention::Session => "session",
            Retention::Persistent => "persistent",
        })
    }
}

/// What the service behind an LLM contract does with what it is sent, beyond answering.
/// Unset means unspecified, not safe: a gate policy that cares asks for a value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contract {
    /// How long the service may keep what it is sent (`retention` in connections.toml).
    pub retention: Option<Retention>,
    /// The service may route a request to another model of the family it deems fit
    /// (Bedrock's smart routing): which model answers is then the service's choice, and a
    /// contract cannot pin the models a request may use.
    pub routing: bool,
}

impl Contract {
    pub fn check(&self, name: &str, choice: &Choice) -> Result<(), String> {
        if self.routing && !choice.models.is_empty() {
            return Err(format!(
                "'{name}': with routing the service chooses the model inside the family, so models cannot pin the ones this contract may use;                  turn routing off or drop models"
            ));
        }
        Ok(())
    }
}

/// The models of an LLM contract: its default model and effort, and the models it may use
/// (empty: any the agent takes).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    /// Operator-selected model id per capability tier, scoped to this connection.
    pub tiers: BTreeMap<String, String>,
    pub model: Option<String>,
    pub models: Vec<String>,
    pub effort: Option<String>,
}

impl Choice {
    /// The model and effort of a launch: the person's, or the contract's default.
    pub fn pick(&self, model: Option<&str>, effort: Option<&str>) -> Result<(Option<String>, Option<String>), String> {
        let m = model.map(str::to_owned).or_else(|| self.model.clone());
        if let Some(m) = &m {
            if !self.models.is_empty() && !self.models.contains(m) {
                return Err(format!("model '{m}' is not one this LLM may use: {}", self.models.join(", ")));
            }
        }
        Ok((m, effort.map(str::to_owned).or_else(|| self.effort.clone())))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LlmDef {
    #[serde(default)]
    tiers: BTreeMap<String, String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    retention: Option<Retention>,
    #[serde(default)]
    routing: bool,
    #[serde(default)]
    adapter: Option<String>,
    #[serde(default)]
    adapter_sha256: Option<String>,
    #[serde(default)]
    agent: Agent,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    settings: toml::Table,
}

impl Connections {
    /// `<dir>/connections.toml`; a missing file defines nothing.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join(CONNECTIONS_FILE);
        let mut connections = match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let registered = crate::generation_registry::load(dir)?;
        if !registered.is_empty() {
            let builtins = crate::perceive::builtin();
            for entry in registered {
                let name = entry.engine.name.clone();
                if connections.kind(&name).is_some() || builtins.iter().any(|engine| engine.name == name) {
                    return Err(format!("generation extension '{name}' conflicts with an existing connection or engine"));
                }
                connections.defs.insert(name, Kind::Engine(entry.engine));
            }
        }
        Ok(connections)
    }

    pub fn parse(text: &str) -> Result<Self, crate::CptError> {
        let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut defs = BTreeMap::new();
        let mut effects: BTreeMap<String, BTreeMap<String, crate::act::Effect>> = BTreeMap::new();
        let mut spend: BTreeMap<String, BTreeMap<String, crate::spend::Declared>> = BTreeMap::new();
        let mut asked_by: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut personal = std::collections::BTreeSet::new();
        let mut external_session = std::collections::BTreeSet::new();
        let mut answer_within = BTreeMap::new();
        let mut table = table;
        let mut reads = tool_patterns(&mut table, "reads")?;
        // Only where the hook answers for the person: a connector cpt starts has its bridge.
        let what = "confirm lists, per sign-in connector (claude-ai, claude-ai:<name>), the tools a person keeps deciding; \
                    a connection is no longer named 'confirm' (rename it)";
        let confirm = tool_patterns(&mut table, "confirm").map_err(|e| format!("{e}: {what}"))?;
        if let Some(k) = confirm.keys().find(|k| hosted_kind(k).is_none()) {
            return Err(format!("confirm.{k}: {what}").into());
        }
        let secret_help = crate::secret_help::take(&mut table)?;
        for (name, v) in table {
            if !crate::name::ok(&name) || reserved(&name) {
                return Err(format!(
                    "'{name}' cannot be defined: use lowercase letters, digits, '-' and '_', a letter or digit first, at most 63, and not a built-in name"
                )
                .into());
            }
            let toml::Value::Table(mut t) = v else { return Err(format!("'{name}' must be a table").into()) };
            let kind = t.remove("kind").and_then(|k| k.as_str().map(str::to_owned)).unwrap_or_default();
            let bad = |e: toml::de::Error| format!("'{name}': {e}");
            let k = match kind.as_str() {
                "llm" => {
                    let d: LlmDef = t.try_into().map_err(bad)?;
                    let (agent, wasm) = match (d.adapter, d.adapter_sha256) {
                        (None, None) => (d.agent, None),
                        (Some(path), Some(sha256)) => {
                            if d.agent != Agent::default() {
                                return Err(format!("'{name}': an adapter replaces agent; give one of them").into());
                            }
                            let p = Path::new(&path);
                            if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                                return Err(format!("'{name}': the adapter lives in cpt's config folder (a relative path without ..)").into());
                            }
                            let Some(sha256) = cpt_client::sha256_pin(&sha256) else {
                                return Err(format!("'{name}': adapter_sha256 must be 64 hex digits").into());
                            };
                            (Agent::Wasm, Some(WasmRef { path, sha256 }))
                        }
                        _ => return Err(format!("'{name}': an adapter needs both adapter and adapter_sha256").into()),
                    };
                    // Settings that carry the compartment's own controls belong to cpt (a
                    // loaded adapter's are checked when it is loaded).
                    if let Some(a) = crate::adapter::for_agent(agent) {
                        let reserved = a.describe().reserved_settings;
                        if let Some(r) = d.settings.keys().find(|k| reserved.contains(k)) {
                            let hint = if r.starts_with("model") || r == "effortLevel" { " (give model, models and effort beside settings)" } else { "" };
                            return Err(crate::CptError::refused(format!("'{name}' may not set '{r}'; cpt run owns it{hint}")));
                        }
                    }
                    let settings = match serde_json::to_value(&d.settings).map_err(|e| e.to_string())? {
                        Value::Object(m) => m,
                        _ => Map::new(),
                    };
                    let choice = Choice { model: d.model, models: d.models, effort: d.effort, tiers: d.tiers };
                    for (tier, model) in &choice.tiers {
                        if !cpt_adapter::TIERS.contains(&tier.as_str()) || model.is_empty() || model.contains('*') {
                            return Err(format!("'{name}': tiers must map {} to concrete model names", cpt_adapter::TIERS.join(", ")).into());
                        }
                        choice.pick(Some(model), None).map_err(|e| format!("'{name}': tier {tier}: {e}"))?;
                    }
                    choice.pick(None, None).map_err(|e| format!("'{name}': its default {e}"))?;
                    let contract = Contract { retention: d.retention, routing: d.routing };
                    contract.check(&name, &choice)?;
                    Kind::Llm { agent, env: d.env, settings, wasm, choice, contract }
                }
                "connector" => {
                    if let Some(r) = t.remove("reads") {
                        let list: Vec<String> = r.try_into().map_err(|_| format!("'{name}': reads is a list of tool names or patterns"))?;
                        check_patterns(&format!("'{name}': reads"), &list)?;
                        reads.insert(name.clone(), list);
                    }
                    if let Some(e) = t.remove("effects") {
                        let table: BTreeMap<String, crate::act::Effect> = e
                            .try_into()
                            .map_err(|_| format!("'{name}': effects is a table of tool names (or patterns) and \"reversible\" or \"irreversible\""))?;
                        if let Some(bad) = table.keys().find(|k| k.contains(':')) {
                            return Err(format!("'{name}': effects names {bad:?}: a tool name, or a pattern with * at its start or end").into());
                        }
                        check_patterns(&format!("'{name}': effects"), table.keys())?;
                        effects.insert(name.clone(), table);
                    }
                    let one_write = |key: &str, tool: &str| {
                        // A tool that is read is called with no decision at all.
                        let read = reads.get(&name).is_some_and(|r| reads_tool(r, tool));
                        if tool.contains('*') || read || effects.get(&name).and_then(|t| crate::act::effect_of(t, tool)).is_none() {
                            return Err(format!("'{name}': {key} names {tool:?}: one tool by its full name, which its effects cover and its reads do not"));
                        }
                        Ok(())
                    };
                    if let Some(s) = t.remove("spend") {
                        let table: BTreeMap<String, crate::spend::Declared> = s
                            .try_into()
                            .map_err(|e| format!("'{name}': spend is a table of tool names, each {{ amount, currency, to }} naming arguments: {e}"))?;
                        for (tool, d) in &table {
                            d.check().map_err(|e| format!("'{name}': spend.{tool}: {e}"))?;
                            one_write("spend", tool)?;
                        }
                        spend.insert(name.clone(), table);
                    }
                    if let Some(a) = t.remove("asked_by") {
                        let table: BTreeMap<String, String> =
                            a.try_into().map_err(|_| format!("'{name}': asked_by is a table of tool names, each with the name of an extension"))?;
                        for (tool, ext) in &table {
                            if !crate::name::ok(ext) {
                                return Err(format!("'{name}': asked_by.{tool} = {ext:?} is not the name of an extension (<config>/ext/<name>.toml)").into());
                            }
                            one_write("asked_by", tool)?;
                        }
                        asked_by.insert(name.clone(), table);
                    }
                    if !t.contains_key("command") && !t.contains_key("url") {
                        return Err(format!("connector '{name}' needs a command or a url").into());
                    }
                    check_reach(&name, &t)?;
                    match t.remove("external_session") {
                        None | Some(toml::Value::Boolean(false)) => {}
                        Some(toml::Value::Boolean(true)) if t.contains_key("command") && !t.contains_key("url") => {
                            external_session.insert(name.clone());
                        }
                        _ => return Err(format!("connector '{name}': external_session is a boolean for command connectors").into()),
                    }
                    if let Some(v) = t.remove("answer_within") {
                        // A remote connector's answer passes the bridge, which has its own limit.
                        if t.contains_key("url") {
                            return Err(format!(
                                "connector '{name}': answer_within is for command connectors; a url connector's exchange ends within 10 minutes"
                            )
                            .into());
                        }
                        let max = cpt_services::act::ANSWER_WITHIN_MAX;
                        let secs = v.as_str().ok_or_else(|| "a time in quotes".to_owned()).and_then(cpt_client::duration);
                        let secs = secs.ok().and_then(|s| u64::try_from(s).ok()).filter(|s| (1..=max).contains(s));
                        let Some(secs) = secs else {
                            return Err(format!("connector '{name}': answer_within is a time such as \"25m\", from 1s to {}h", max / 3600).into());
                        };
                        answer_within.insert(name.clone(), secs);
                    }
                    match t.remove("personal") {
                        None | Some(toml::Value::Boolean(false)) => {}
                        Some(toml::Value::Boolean(true)) => {
                            personal.insert(name.clone());
                        }
                        Some(_) => return Err(format!("connector '{name}': personal is true or false").into()),
                    }
                    match serde_json::to_value(&t).map_err(|e| e.to_string())? {
                        Value::Object(m) => Kind::Connector(m),
                        _ => unreachable!("a table serializes to an object"),
                    }
                }
                "engine" => {
                    t.insert("name".into(), toml::Value::String(name.clone()));
                    let mut e: Engine = t.try_into().map_err(bad)?;
                    // The driver's pin as cpt keeps it (lowercase); one that is none stays
                    // as written and the declaration's check refuses it.
                    if let Some(pin) = e.driver_sha256.as_deref().and_then(cpt_client::sha256_pin) {
                        e.driver_sha256 = Some(pin);
                    }
                    crate::perceive::check_operator_engine(&e)?;
                    Kind::Engine(e)
                }
                "external" => {
                    if !t.is_empty() {
                        let keys: Vec<&str> = t.keys().map(String::as_str).collect();
                        return Err(format!("'{name}' is a destination only (kind = \"external\"): it takes no other keys, not {}", keys.join(", ")).into());
                    }
                    Kind::External
                }
                other => return Err(format!("'{name}' has kind {other:?}; use llm, connector, engine or external").into()),
            };
            defs.insert(name, k);
        }
        // Resolve after parsing so declaration order cannot affect model selection.
        let mut resolved = Vec::new();
        for (name, kind) in &defs {
            if let Kind::Engine(engine) = kind {
                if let Some(reference) = &engine.model_ref {
                    if let Some(adapter) = crate::adapter::by_name(reference).filter(|_| built_in_llms().contains(&reference.as_str())) {
                        if adapter.media_job(engine.verb.name()).is_none() {
                            return Err(format!("engine '{name}': {reference} does not support {} generation", engine.verb.name()).into());
                        }
                        continue;
                    }
                    let model = crate::generation_api::resolve(defs.get(reference), engine.verb)
                        .map_err(|e| format!("engine '{name}', model_ref '{reference}': {e}"))?;
                    resolved.push((name.clone(), model));
                }
            }
        }
        for (name, model) in resolved {
            if let Some(Kind::Engine(engine)) = defs.get_mut(&name) {
                engine.generation_model = Some(Box::new(model));
            }
        }
        Ok(Self { defs, personal, reads, effects, spend, asked_by, confirm, external_session, answer_within, secret_help })
    }

    /// What `name` is, or `None` if nobody defines it.
    pub fn kind(&self, name: &str) -> Option<Kind> {
        if let Some(agent) = built_in_llms().into_iter().find(|n| *n == name).map(Agent::Builtin) {
            return Some(Kind::Llm { agent, env: BTreeMap::new(), settings: Map::new(), wasm: None, choice: Choice::default(), contract: Contract::default() });
        }
        match name {
            // A sign-in's connectors (`claude-ai`), or one of them (`claude-ai:Gmail`,
            // `claude-ai:Monday.com`, `chatgpt:gmail`), before the rule that makes a name with a
            // dot a host.
            n if hosted_kind(n).is_some() => hosted_kind(n).map(Kind::Hosted),
            WEB => Some(Kind::Web),
            n if n.contains('.') => Some(Kind::Host),
            n => self.defs.get(n).cloned(),
        }
    }

    /// The operator's engines.
    pub fn engines(&self) -> Vec<Engine> {
        self.defs.values().filter_map(|k| if let Kind::Engine(e) = k { Some(e.clone()) } else { None }).collect()
    }

    /// What the name `n` in `label`'s allow is, or why the label cannot have it: the one
    /// check behind [`Self::resolve`] and [`Self::blocked`].
    fn allowed(&self, label: &Label, n: &str) -> Result<Kind, NotAllowed> {
        let kind = self.kind(n).ok_or(NotAllowed::Undefined)?;
        if self.personal.contains(n) && !label.personal {
            return Err(NotAllowed::Personal);
        }
        Ok(kind)
    }

    /// Every name a label allows, resolved; an undefined name is an error.
    pub fn resolve(&self, label: &Label) -> Result<Vec<(String, Kind)>, String> {
        label
            .allow
            .iter()
            .map(|n| match self.allowed(label, n) {
                Err(NotAllowed::Personal) => Err(format!(
                    "compartment '{}' allows '{n}', which is the person's own (personal = true): only the personal compartment (self) uses it, and routes what it brings in",
                    label.compartment
                )),
                Ok(k) => Ok((n.clone(), k)),
                Err(NotAllowed::Undefined) => Err(format!(
                    "compartment '{}' allows '{n}', which {CONNECTIONS_FILE} (in cpt's config folder, ~/.config/cpt or \
                     $CPT_CONFIG_DIR) does not define{}: add it there (`cpt llms` prints entries for LLMs, `cpt connectors` \
                     for the MCP servers your LLMs use; a name that is only a destination for an external agent is \
                     `[{n}]` with `kind = \"external\"`), or remove '{n}' from the label's allow",
                    label.compartment,
                    near_miss(n).map(|b| format!(" (did you mean the built-in '{b}'?)")).unwrap_or_default()
                )),
            })
            .collect()
    }
}

impl Connections {
    /// Whether `connections.toml` itself defines `name` (not a built-in name).
    pub fn defines(&self, name: &str) -> bool {
        self.defs.contains_key(name)
    }

    /// Why [`Self::resolve`] refuses `label`, naming every name in the way and its fix
    /// (`None`: it resolves). For answers that go on without the label's connections and say
    /// what delegate, guide and a launch wait for.
    pub fn blocked(&self, label: &Label) -> Option<String> {
        let (mut undefined, mut personal) = (Vec::new(), Vec::new());
        for n in &label.allow {
            let list = match self.allowed(label, n) {
                Ok(_) => continue,
                Err(NotAllowed::Undefined) => &mut undefined,
                Err(NotAllowed::Personal) => &mut personal,
            };
            let quoted = format!("'{n}'");
            if !list.contains(&quoted) {
                list.push(quoted);
            }
        }
        let mut why = Vec::new();
        if !undefined.is_empty() {
            why.push(format!(
                "{}, which {CONNECTIONS_FILE} does not define (define each name there, declare one that is only a destination with \
                 kind = \"external\", or remove it from the label's allow)",
                undefined.join(", ")
            ));
        }
        if !personal.is_empty() {
            why.push(format!(
                "{}, which only the personal compartment (self) may use (personal = true; remove it from the label's allow)",
                personal.join(", ")
            ));
        }
        (!why.is_empty()).then(|| {
            format!("compartment '{}' allows {}: delegate and cpt guide cannot resolve the label until this is fixed", label.compartment, why.join("; and "))
        })
    }

    /// The names `connections.toml` defines.
    pub fn names(&self) -> Vec<String> {
        self.defs.keys().cloned().collect()
    }

    /// Every secret the definitions name (`{secret:<name>}`, an LLM's `key_secret`), with the
    /// definitions that name it.
    pub fn secret_uses(raw: &str) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let Ok(table) = toml::from_str::<toml::Table>(raw) else { return out };
        for (name, v) in table.into_iter().filter(|(n, v)| !crate::secret_help::is_help(n, v)) {
            let text = serde_json::to_string(&v).unwrap_or_default();
            let mut names = crate::secrets::references(&text);
            // An LLM's key_secret is a setting (settings = { ..., key_secret = "<name>" }).
            if let Some(k) =
                v.get("key_secret").and_then(|k| k.as_str()).or_else(|| v.get("settings").and_then(|s| s.get("key_secret")).and_then(|k| k.as_str()))
            {
                names.push(k.to_owned());
            }
            for s in names {
                let users = out.entry(s).or_default();
                if !users.contains(&name) {
                    users.push(name.clone());
                }
            }
        }
        out
    }
}

/// A built-in name `n` was probably meant to be (`claude_ai:Gmail` → `claude-ai:Gmail`,
/// `Claude` → `claude`).
pub fn near_miss(n: &str) -> Option<String> {
    let (head, tail) = match n.split_once(':') {
        Some((h, t)) => (h, Some(t)),
        None => (n, None),
    };
    let key = crate::label::connector_key(head);
    let built: Vec<&str> = match tail {
        Some(_) => Vec::new(),
        None => built_in_names().into_iter().filter(|n| *n != "cpt").collect(),
    };
    // A sign-in's kind, or its vendor's name (`openai:gmail` → `chatgpt:gmail`; `anthropic`
    // alone → `claude`, the vendor's LLM).
    let hosted = crate::hosted::all().into_iter().find_map(|(a, h)| {
        let hit = crate::label::connector_key(&h.kind) == key || crate::label::connector_key(&h.provider) == key;
        hit.then(|| if tail.is_none() && crate::label::connector_key(&h.provider) == key { a.describe().name } else { h.kind })
    });
    let b = built.iter().find(|b| crate::label::connector_key(b) == key).map(|b| (*b).to_owned()).or(hosted)?;
    Some(match tail {
        Some(t) => format!("{b}:{t}"),
        None => b,
    })
}

/// The sign-in kind `n` is, or names one connector of (the name after the colon has a
/// letter or digit and no control character).
fn hosted_kind(n: &str) -> Option<String> {
    let k = crate::hosted::kind_of(n)?;
    if n == k {
        Some(k)
    } else {
        hosted_app(n)
    }
}

/// The kind of the sign-in when `n` names one of its connectors (`claude-ai:Gmail`): the
/// part after the kind has a letter or digit to compare and no control character. The one
/// rule for a label's allow and for a setup's selection.
pub fn hosted_app(n: &str) -> Option<String> {
    let k = crate::hosted::kind_of(n)?;
    let c = n.strip_prefix(&format!("{k}:"))?;
    (!crate::label::connector_key(c).is_empty() && !c.chars().any(char::is_control)).then_some(k)
}

/// The folder of `me`'s credentials: `<config>/secrets/<compartment>`.
pub fn secrets_dir(config_dir: &Path, me: &CompartmentId) -> PathBuf {
    config_dir.join(SECRETS_DIR).join(me.as_str())
}

/// A connector definition with `{secrets}` filled in.
pub fn with_secrets(def: &Map<String, Value>, secrets: &Path) -> Value {
    let mut v = Value::Object(def.clone());
    fill(&mut v, &secrets.to_string_lossy());
    v
}

/// A connector's definition for a session of `me`: `{secrets}` filled in, and the whole
/// connector put behind cpt's bridge (`cpt __mcp-bridge <me>`), whatever it is. The bridge
/// fills the `{secret:<name>}` values in its own memory (a remote one's URL and headers, a
/// command one's environment), so they never reach a file the agent could read, and it
/// checks every `tools/call` against the launch's gate policies before the connector sees
/// it: enforcement on the data path, where a refused call never happens. `{secret:` in a
/// command connector anywhere but its env is refused. `run` and `root` name the launch,
/// for the bridge's policies and records.
#[allow(clippy::too_many_arguments)]
pub fn for_session(
    name: &str,
    def: &Map<String, Value>,
    secrets: &Path,
    me: &CompartmentId,
    cpt_exe: &Path,
    pass_env: &[(String, String)],
    run: &str,
    root: &Path,
) -> Result<Value, String> {
    let mut v = with_secrets(def, secrets);
    // A remote connector without a type is streamable HTTP (as `cpt connectors` writes it);
    // Claude Code would otherwise take it for a program to start.
    if let Some(m) = v.as_object_mut().filter(|m| m.contains_key("url") && !m.contains_key("type") && !m.contains_key("command")) {
        m.insert("type".into(), Value::from("http"));
    }
    let mut launch_env = Map::new();
    launch_env.insert("CPT_SESSION".into(), json!(me.as_str()));
    launch_env.insert("CPT_MCP_NAME".into(), json!(name));
    launch_env.insert("CPT_RUN".into(), json!(run));
    launch_env.insert("CPT_ROOT".into(), json!(root.to_string_lossy()));
    // The launch's key goes with its name: the bridge shows it as the session does.
    for (k, val) in pass_env.iter().filter(|(k, _)| STORE_ENV.contains(&k.as_str()) || k == crate::life::KEY_ENV) {
        launch_env.insert(k.clone(), json!(val));
    }
    if v.as_object().is_some_and(|m| m.contains_key("url")) {
        return bridge(name, &v, me, cpt_exe, launch_env);
    }
    // A command connector: the bridge starts it as its child.
    let in_env = v.get("env").and_then(Value::as_object).is_some_and(|e| e.values().any(|x| x.as_str().is_some_and(|s| s.contains("{secret:"))));
    let mut elsewhere = v.clone();
    if let Some(m) = elsewhere.as_object_mut() {
        m.remove("env");
    }
    if elsewhere.to_string().contains("{secret:") {
        return Err(format!("connector '{name}': {{secret:<name>}} goes in its env, where cpt fills it in when the connector starts"));
    }
    let _ = in_env;
    let m = v.as_object().cloned().ok_or("a connector is a table")?;
    let command = m.get("command").and_then(Value::as_str).ok_or_else(|| format!("connector '{name}': needs a command or a url"))?.to_owned();
    let args: Vec<String> = m.get("args").and_then(Value::as_array).cloned().unwrap_or_default().iter().filter_map(|a| a.as_str().map(str::to_owned)).collect();
    let connector_env = m.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
    for val in connector_env.values() {
        if !val.is_string() {
            return Err(format!("connector '{name}': each env value is text"));
        }
    }
    let mut env = launch_env;
    if let Some(h) = m.get("hosts") {
        env.insert("CPT_MCP_HOSTS".into(), json!(h.to_string()));
    }
    env.insert("CPT_MCP_COMMAND".into(), json!(command));
    env.insert("CPT_MCP_ARGS".into(), json!(serde_json::to_string(&args).map_err(|e| e.to_string())?));
    env.insert("CPT_MCP_ENV".into(), json!(Value::Object(connector_env).to_string()));
    Ok(json!({
        "command": cpt_exe.to_string_lossy(),
        "args": ["__mcp-bridge", me.as_str()],
        "env": Value::Object(env),
    }))
}

/// The `{secret:<name>}` names a connector uses: in its env, and for a remote one in its
/// URL and headers.
pub fn secret_names(def: &Map<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = ["env", "headers"]
        .iter()
        .filter_map(|k| def.get(*k).and_then(Value::as_object))
        .flat_map(|e| e.values().filter_map(Value::as_str).flat_map(crate::secrets::references))
        .collect();
    out.extend(def.get("url").and_then(Value::as_str).map(crate::secrets::references).unwrap_or_default());
    out
}

/// The variables that say what a bridge runs: its connector's name, program or URL, and
/// everything a secret may be filled into.
const BRIDGED: [&str; 8] =
    ["CPT_MCP_NAME", "CPT_MCP_COMMAND", "CPT_MCP_ARGS", "CPT_MCP_ENV", "CPT_MCP_HOSTS", "CPT_MCP_URL", "CPT_MCP_TYPE", "CPT_MCP_HEADERS"];

/// What a bridge is told to run, as one hash of the [`BRIDGED`] variables in `env`. A
/// launch's record keeps it for each connector of the session ([`for_session`]), and the
/// bridge compares its own environment with the record before it fills a secret: a launch
/// starts only the connectors cpt gave it, as cpt wrote them. (Each value goes in with its
/// length, so no two environments read as the same text.)
pub fn bridged_sha256(env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut text = String::new();
    for k in BRIDGED {
        // An empty value is one that is not set, however the agent's configuration carries it.
        match env(k).filter(|v| !v.is_empty()) {
            Some(v) => text.push_str(&format!("{k}={}:{v}\n", v.len())),
            None => text.push_str(&format!("{k}\n")),
        }
    }
    crate::audit::sha256_hex(text.as_bytes())
}

/// The environment cpt passes on so that it finds the store where the session's cpt does.
const STORE_ENV: [&str; 4] = ["CPT_CONFIG_DIR", "CPT_SECRET_BACKEND", "CPT_FILE_SECRETS", "CPT_STATE_DIR"];

/// A remote connector (`url`) as a stdio server behind the bridge: `cpt __mcp-bridge
/// <compartment>` fills the secrets of its URL and headers in its own memory and decides every
/// call on the data path.
fn bridge(name: &str, v: &Value, me: &CompartmentId, cpt_exe: &Path, mut env: Map<String, Value>) -> Result<Value, String> {
    let Some(m) = v.as_object() else { return Err(format!("connector '{name}' is not a table")) };
    let Some(url) = m.get("url").and_then(Value::as_str) else { return Err(format!("connector '{name}' has no url")) };
    let headers = m.get("headers").cloned().unwrap_or_else(|| json!({}));
    let Value::Object(h) = &headers else { return Err(format!("connector '{name}': headers is a table of names and values")) };
    if h.values().any(|x| !x.is_string()) {
        return Err(format!("connector '{name}': each header is text"));
    }
    let mut rest = m.clone();
    for k in ["url", "headers", "type", "env"] {
        rest.remove(k);
    }
    if Value::Object(rest).to_string().contains("{secret:") {
        return Err(format!("connector '{name}': {{secret:<name>}} goes in its url, headers or env"));
    }
    let kind = m.get("type").and_then(Value::as_str).unwrap_or("http");
    crate::mcp_bridge::Transport::parse(kind).map_err(|e| format!("connector '{name}': {e}"))?;
    env.insert("CPT_MCP_URL".into(), json!(url));
    env.insert("CPT_MCP_TYPE".into(), json!(kind));
    env.insert("CPT_MCP_HEADERS".into(), json!(headers.to_string()));
    Ok(json!({
        "command": cpt_exe.to_string_lossy(),
        "args": ["__mcp-bridge", me.as_str()],
        "env": Value::Object(env),
    }))
}

/// The placeholders the bridge fills when it starts a connector: `{proxy}` (the address of
/// cpt's door, for a connector with `hosts`) and `{work}` (the compartment's
/// `work/<connector>/` folder).
pub const BRIDGE_PLACEHOLDERS: [&str; 2] = ["{proxy}", "{work}"];

/// A connector's `hosts`: the only hosts it may reach, through cpt's door (`{proxy}` in its
/// args or env, and the usual proxy variables). For a connector cpt starts (`command`);
/// `{proxy}` without hosts is an error.
fn check_reach(name: &str, t: &toml::Table) -> Result<(), String> {
    let hosts = match t.get("hosts") {
        None => None,
        Some(h) => {
            let list: Vec<String> = h.clone().try_into().map_err(|_| format!("connector '{name}': hosts is a list of host names"))?;
            if list.is_empty() {
                return Err(format!("connector '{name}': hosts names at least one host (leave it out for a connector that reaches what it likes)"));
            }
            for x in &list {
                crate::egress::check_host(x).map_err(|e| format!("connector '{name}': {e}"))?;
            }
            Some(list)
        }
    };
    if hosts.is_some() && !t.contains_key("command") {
        return Err(format!("connector '{name}': hosts is for a connector cpt starts (command), not a remote one"));
    }
    let used = |p: &str| ["args", "env"].iter().any(|k| t.get(*k).is_some_and(|v| v.to_string().contains(p)));
    if used("{proxy}") && hosts.is_none() {
        return Err(format!("connector '{name}': {{proxy}} is cpt's door, opened for the connector's hosts: give hosts"));
    }
    Ok(())
}

fn fill(v: &mut Value, secrets: &str) {
    match v {
        Value::String(s) => *s = s.replace("{secrets}", secrets),
        Value::Array(a) => a.iter_mut().for_each(|x| fill(x, secrets)),
        Value::Object(m) => m.values_mut().for_each(|x| fill(x, secrets)),
        _ => {}
    }
}
