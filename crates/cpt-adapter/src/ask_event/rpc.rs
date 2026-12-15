//! Client messages for an agent on stdio. The adapter checks hooks before opening
//! a Codex thread. The host owns request ids, deadlines and the process.
use crate::AskProtocol;
use serde_json::{json, Value};

/// A message for the host to send: a request (the host gives it its id) or a notification.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub method: &'static str,
    pub params: Value,
    /// A request, which the agent answers; otherwise a notification.
    pub request: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Codex,
    Acp,
}

/// Codex runs only hooks someone trusted, and its app-server does not take the
/// command-line flag that trusts them. cpt wrote these hooks itself (into the
/// compartment's own `CODEX_HOME`), so it trusts exactly those, by their current hash, and
/// checks: a session whose cpt hooks would not run does not start.
fn trust_cpt_hooks(cwd: &str, valid_name: fn(&str) -> bool, call: &mut impl FnMut(&str, Value) -> Result<Value, String>) -> Result<(), String> {
    fn cpt_hooks(list: &Value, valid_name: fn(&str) -> bool) -> Vec<&Value> {
        list["data"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|d| d["hooks"].as_array().into_iter().flatten())
            .filter(|h| {
                h["source"] == "user"
                    && h["command"].as_str().is_some_and(|c| c.ends_with(" hook codex") || c.rsplit_once(" hook llm ").is_some_and(|(_, n)| valid_name(n)))
            })
            .collect()
    }
    // Only trust status may change. Listing order is not significant.
    fn identities<'a>(hooks: &[&'a Value]) -> Vec<[Option<&'a str>; 3]> {
        let mut ids: Vec<_> = hooks.iter().map(|h| ["command", "key", "currentHash"].map(|k| h[k].as_str())).collect();
        ids.sort_unstable();
        ids
    }
    let list = call("hooks/list", json!({ "cwd": cwd }))?;
    let hooks = cpt_hooks(&list, valid_name);
    if hooks.is_empty() {
        return Err("Codex lists none of cpt's hooks; the session does not start".into());
    }
    let mut state = serde_json::Map::new();
    for h in hooks.iter().filter(|h| h["trustStatus"] != "trusted") {
        let (Some(key), Some(hash)) = (h["key"].as_str(), h["currentHash"].as_str()) else { continue };
        state.insert(key.to_owned(), json!({ "trusted_hash": hash }));
    }
    if !state.is_empty() {
        let edit = json!({ "keyPath": "hooks.state", "value": state, "mergeStrategy": "upsert" });
        call("config/batchWrite", json!({ "edits": [edit], "reloadUserConfig": true }))?;
    }
    let verified = call("hooks/list", json!({ "cwd": cwd }))?;
    let after = cpt_hooks(&verified, valid_name);
    if identities(&hooks) != identities(&after) {
        return Err("Codex hooks changed during verification; the session does not start. Check the hook configuration and retry.".into());
    }
    if let Some(h) = after.iter().find(|h| h["trustStatus"] != "trusted") {
        return Err(format!("Codex does not trust cpt's hook {} ({}); the session does not start", h["key"], h["trustStatus"]));
    }
    Ok(())
}

impl Kind {
    pub fn for_protocol(protocol: AskProtocol) -> Option<Self> {
        match protocol {
            AskProtocol::ClaudeStreamJson => None,
            AskProtocol::CodexAppServer => Some(Self::Codex),
            AskProtocol::Acp => Some(Self::Acp),
        }
    }

    pub fn boot_seconds(self) -> u64 {
        match self {
            Self::Codex => 60,
            Self::Acp => 90,
        }
    }

    pub fn waits_for_completion(self) -> bool {
        self == Self::Codex
    }

    /// The host supplies I/O under one deadline and validates configured adapter names.
    pub fn start(
        self,
        version: &str,
        cwd: &str,
        resume: Option<&str>,
        display: &str,
        valid_name: fn(&str) -> bool,
        mut call: impl FnMut(&str, Value) -> Result<Value, String>,
    ) -> Result<String, String> {
        let init = call("initialize", self.initialize(version))?;
        if self == Self::Codex {
            trust_cpt_hooks(cwd, valid_name, &mut call)?;
        }
        let (method, params) = self.open(cwd, resume, &init, display)?;
        self.session_id(resume, &call(method, params)?)
    }

    pub fn protocol(self) -> AskProtocol {
        match self {
            Self::Codex => AskProtocol::CodexAppServer,
            Self::Acp => AskProtocol::Acp,
        }
    }

    pub fn initialize(self, version: &str) -> Value {
        let client = json!({"name":"cpt", "version":version});
        match self {
            Self::Codex => json!({"clientInfo":client}),
            Self::Acp => json!({"protocolVersion":1, "clientInfo":client,
                "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false}}),
        }
    }

    pub fn open(self, cwd: &str, resume: Option<&str>, init: &Value, display: &str) -> Result<(&'static str, Value), String> {
        Ok(match (self, resume) {
            (Self::Codex, None) => ("thread/start", json!({"cwd":cwd, "approvalPolicy":"never"})),
            (Self::Codex, Some(id)) => ("thread/resume", json!({"threadId":id, "cwd":cwd, "approvalPolicy":"never"})),
            (Self::Acp, None) => ("session/new", json!({"cwd":cwd, "mcpServers":[]})),
            (Self::Acp, Some(id)) => {
                if init["agentCapabilities"]["loadSession"] != true {
                    return Err(format!("{display} cannot resume a session over ACP"));
                }
                ("session/load", json!({"sessionId":id, "cwd":cwd, "mcpServers":[]}))
            }
        })
    }

    pub fn session_id(self, resume: Option<&str>, result: &Value) -> Result<String, String> {
        match self {
            Self::Codex => result["thread"]["id"].as_str().or_else(|| result["threadId"].as_str()).ok_or("Codex gave no thread id"),
            Self::Acp => resume.or_else(|| result["sessionId"].as_str()).ok_or("the agent gave no session id"),
        }
        .map(str::to_owned)
        .map_err(str::to_owned)
    }

    pub fn prompt(self, session: &str, task: &str) -> (&'static str, Value) {
        match self {
            Self::Codex => ("turn/start", json!({"threadId":session,"input":[{"type":"text","text":task,"text_elements":[]}]})),
            Self::Acp => ("session/prompt", json!({"sessionId":session,"prompt":[{"type":"text","text":task}]})),
        }
    }

    /// How to ask the agent to cancel its turn in progress, in its own protocol: `session` is
    /// the conversation's id, `started` the agent's whole response to the prompt (`prompt`'s
    /// request), if it came, as the host kept it without reading it. `None` when there is no
    /// way yet (Codex names the turn to cancel by the id in that response): the host's close
    /// is then the only stop. The host does not wait for an answer.
    ///
    /// ACP: the `session/cancel` notification; the prompt then answers `cancelled`.
    /// Codex: the `turn/interrupt` request with the thread and turn ids; the turn then
    /// completes as `interrupted`. (Codex's form is not checked against a real Codex yet; a
    /// form it refuses leaves the turn to the host's close, as with no cancel.)
    pub fn cancel(self, session: &str, started: Option<&Value>) -> Option<Message> {
        match self {
            Self::Acp => Some(Message { method: "session/cancel", params: json!({"sessionId":session}), request: false }),
            Self::Codex => {
                let turn = started?["turn"]["id"].as_str()?;
                Some(Message { method: "turn/interrupt", params: json!({"threadId":session, "turnId":turn}), request: true })
            }
        }
    }

    pub fn answer(self, response: &Value, text: String) -> Result<String, String> {
        match (self, response["stopReason"].as_str()) {
            (Self::Acp, Some("refusal")) => Err("the agent refused".into()),
            (Self::Acp, Some("cancelled")) => Err("the turn was cancelled".into()),
            (Self::Acp, Some("max_tokens" | "max_turn_requests")) => Err("the agent reached its turn limit; check the partial work before continuing".into()),
            _ => Ok(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind::*, *};

    #[test]
    fn a_changed_hook_stops_start_before_open() {
        let mut methods = Vec::new();
        let result = Codex.start("1", "/work", None, "test", |_| true, |method, _| {
            methods.push(method.to_owned());
            Ok(json!({"data":[{"hooks":[{"source":"user", "command":"cpt hook codex", "trustStatus":"trusted", "key":"a", "currentHash":methods.len().to_string()}]}]}))
        });
        assert!(result.unwrap_err().contains("changed"));
        assert_eq!(methods, ["initialize", "hooks/list", "hooks/list"]);
    }

    #[test]
    fn codex_never_requests_approval_and_uses_the_returned_thread() {
        for (resume, method) in [(None, "thread/start"), (Some("old"), "thread/resume")] {
            let (name, params) = Codex.open("/work", resume, &Value::Null, "test").unwrap();
            assert_eq!(name, method);
            assert_eq!(params["approvalPolicy"], "never");
            assert_eq!(params["threadId"].as_str(), resume);
        }
        for reply in [json!({"thread":{"id":"new"}}), json!({"threadId":"new"})] {
            let id = Codex.session_id(Some("old"), &reply).unwrap();
            assert_eq!(Codex.prompt(&id, "task"), ("turn/start", json!({"threadId":"new","input":[{"type":"text","text":"task","text_elements":[]}]})));
        }
        assert!(Codex.session_id(Some("old"), &Value::Null).is_err());
    }

    #[test]
    fn a_turn_is_cancelled_in_each_protocols_own_terms() {
        // ACP: a notification on the session, whatever the prompt's response.
        let m = Acp.cancel("s1", None).unwrap();
        assert_eq!((m.method, m.request), ("session/cancel", false));
        assert_eq!(m.params, json!({"sessionId":"s1"}));
        // Codex: a request naming the turn its turn/start answered with.
        let started = json!({"turn":{"id":"t1","status":"inProgress","items":[]}});
        let m = Codex.cancel("th1", Some(&started)).unwrap();
        assert_eq!((m.method, m.request), ("turn/interrupt", true));
        assert_eq!(m.params, json!({"threadId":"th1","turnId":"t1"}));
        // No answer to turn/start yet, or one without the turn's id: no way to name it.
        assert_eq!(Codex.cancel("th1", None), None);
        assert_eq!(Codex.cancel("th1", Some(&json!({}))), None);
    }

    #[test]
    fn acp_offers_no_files_or_terminal_and_only_loads_when_supported() {
        assert_eq!(Acp.initialize("1")["clientCapabilities"], json!({"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false}));
        assert!(Acp.open("/work", Some("id"), &Value::Null, "test").is_err());
        let init = json!({"agentCapabilities":{"loadSession":true}});
        assert_eq!(Acp.open("/work", None, &init, "test").unwrap(), ("session/new", json!({"cwd":"/work","mcpServers":[]})));
        assert_eq!(Acp.open("/work", Some("id"), &init, "test").unwrap(), ("session/load", json!({"cwd":"/work","mcpServers":[],"sessionId":"id"})));
        assert!(Acp.session_id(None, &Value::Null).is_err());
        let id = Acp.session_id(Some("id"), &Value::Null).unwrap();
        assert_eq!(Acp.prompt(&id, "task"), ("session/prompt", json!({"sessionId":"id","prompt":[{"type":"text","text":"task"}]})));
        for reason in ["cancelled", "refusal", "max_tokens", "max_turn_requests"] {
            assert!(Acp.answer(&json!({"stopReason":reason}), "partial".into()).is_err());
        }
    }
}
