//! The seam for connectors an agent's own sign-in reaches, hosted by the agent's vendor
//! (claude.ai's connectors, ChatGPT's apps): cpt lists them and reads through them one call
//! at a time, with no model's summary in between.
//!
//! What differs from agent to agent is how the program is asked; an adapter says exactly
//! that and nothing more:
//! * [`Adapter::hosted`](crate::Adapter::hosted): the `allow` name of them all, who sees
//!   the data, the variable that names the sign-in's folder, the files cpt checks before a
//!   use, and how cpt talks to the program ([`Hosted`]);
//! * [`Adapter::hosted_step`](crate::Adapter::hosted_step): for one [`Op`], given what
//!   the steps before it brought back, the next [`Step`] (run the program once, send one
//!   request, read back a spilled answer) or the [`Answer`].
//!
//! Like the rest of an adapter, this does no I/O: cpt starts the program (in an empty
//! folder of its own, without the environment's LLM settings), reads and removes what a run
//! leaves, and keeps every decision: whether a connector is allowed, and that only tools
//! that read are called (a call through cpt has no person to approve it).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How cpt reaches an agent's hosted connectors.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hosted {
    /// The `allow` name of all of them (`claude-ai`); `<kind>:<name>` names one.
    pub kind: String,
    /// One of them, as a person calls it (`claude.ai connector`, `ChatGPT app`).
    pub noun: String,
    /// Who sees the arguments and the results (`Anthropic`).
    pub provider: String,
    /// The variable that names the sign-in's folder to the program (`CLAUDE_CONFIG_DIR`).
    pub home_var: String,
    /// Other variables the program is started with.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// A file of the sign-in's folder that is there once a person signed in; empty: the
    /// folder being there is enough.
    #[serde(default)]
    pub signed_in: String,
    /// Files of the sign-in's folder cpt reads and hands to
    /// [`Adapter::hosted_guard`](crate::Adapter::hosted_guard) before each use.
    #[serde(default)]
    pub guard: Vec<String>,
    /// Folders of the sign-in's folder where a run leaves an entry named after the run's own
    /// folder: cpt removes those entries after each run, so the data does not stay there.
    #[serde(default)]
    pub leftovers: Vec<String>,
    /// `Some`: one JSON-RPC session on the program's stdio, started with these arguments and
    /// opened with [`Session::open`]; requests of the program's are refused. `None`: one run
    /// of the program per [`Step::Run`].
    #[serde(default)]
    pub session: Option<Session>,
    /// How long one use may take, in seconds.
    pub limit_secs: u64,
    /// A call runs a model (it costs, and takes longer): cpt calls less often.
    #[serde(default)]
    pub model_per_call: bool,
    /// How a tool is known to only read, for the session (`OpenAI marks it read-only`).
    #[serde(default)]
    pub read_only_by: String,
}

/// A JSON-RPC session with the program.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub argv: Vec<String>,
    /// Sent first, in order.
    pub open: Vec<Message>,
}

/// A request (answered) or a notification (`notify`, not answered).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub notify: bool,
}

/// What cpt wants done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// The connectors of the sign-in.
    List,
    /// The tools of one connector (as a person or a session named it).
    Tools { connector: String },
    /// One tool of one connector, as named: what it is called and whether it only reads.
    /// No model may be used for this.
    Find { connector: String, tool: String },
    /// Call `tool` (as [`Op::Find`] answered) of `connector` once, with exactly `args`.
    Call { connector: Connector, tool: String, args: Value },
}

/// The next thing cpt does for an [`Op`]. What it brings back is handed to the next
/// [`Adapter::hosted_step`](crate::Adapter::hosted_step), in order:
/// * [`Step::Run`]: `{"stdout": "...", "stderr": "...", "code": <exit code or null>}`;
/// * [`Step::Request`]: the request's result (an error of the program's ends the op);
/// * [`Step::ReadSpilled`]: the answer read back, or `null`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    /// Run the program once with these arguments (no session).
    Run {
        argv: Vec<String>,
    },
    /// Send one request in the session.
    Request {
        method: String,
        params: Value,
    },
    /// A tool's answer the agent saved to a file instead of passing it on, named in `text`
    /// as [`Adapter::spilled_result`](crate::Adapter::spilled_result) reads it.
    ReadSpilled {
        text: String,
    },
    Done {
        answer: Answer,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    Connectors {
        connectors: Vec<Connector>,
    },
    /// `status`: the connector's own state where the program says it.
    Tools {
        connector: Connector,
        tools: Vec<Tool>,
        status: Option<String>,
    },
    Found {
        connector: Connector,
        tool: Tool,
    },
    Called {
        called: Called,
    },
}

/// A connector of the sign-in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    /// What the program calls it.
    pub id: String,
    /// As a person sees it.
    pub name: String,
    /// What a label allows to use it: `<kind>:<name>`.
    pub allow: String,
    /// Connected and usable now.
    pub connected: bool,
    /// One of the vendor's own (its settings, say), not a connection of the compartment's.
    #[serde(default)]
    pub vendor_own: bool,
}

/// One tool of a connector.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    /// The name [`Op::Call`] takes.
    pub name: String,
    /// The name a person sees.
    pub shown: String,
    /// It only reads, as the vendor marks it or its name shows: only these are called.
    pub read_only: bool,
    #[serde(default)]
    pub description: String,
}

/// One call's answer, as the connector gave it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Called {
    /// MCP content blocks.
    pub content: Value,
    /// Its structured content, `null` if none.
    #[serde(default)]
    pub structured: Value,
    /// The connector itself answered with an error.
    #[serde(default)]
    pub is_error: bool,
    /// What the use cost, when the program says.
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

/// A name compared without case, by its letters and digits only (`Google Drive`,
/// `google-drive` and `google_drive` are the same).
pub fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The text of MCP content (a string, or blocks with `text`).
pub fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl Called {
    /// Its text, then its structured content (where apps put the data; the text is often
    /// only "Action completed.").
    pub fn text(&self) -> String {
        let mut out = text_of(&self.content);
        if out.is_empty() && !self.content.is_null() && self.structured.is_null() {
            out = self.content.to_string();
        }
        if !self.structured.is_null() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&serde_json::to_string_pretty(&self.structured).unwrap_or_default());
        }
        out
    }
}

/// The result of one [`Step::Run`], as cpt hands it back.
pub struct RunOut<'a> {
    pub stdout: &'a str,
    pub stderr: &'a str,
    pub code: Option<i64>,
}

impl<'a> RunOut<'a> {
    pub fn of(v: &'a Value) -> Self {
        RunOut { stdout: v["stdout"].as_str().unwrap_or_default(), stderr: v["stderr"].as_str().unwrap_or_default(), code: v["code"].as_i64() }
    }
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
    /// The start of stderr, for an error.
    pub fn why(&self, n: usize) -> String {
        self.stderr.trim().chars().take(n).collect()
    }
}
