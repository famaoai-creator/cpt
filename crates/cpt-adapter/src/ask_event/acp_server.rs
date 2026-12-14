//! The agent's side of the Agent Client Protocol (ACP) on stdio, for an agent cpt itself
//! runs (`cpt agent acp`): what a client's line asks ([`parse`]), and the messages the
//! agent answers with. Pure: the host reads and writes the lines, and decides what each
//! request does and whether it is allowed. [`super::rpc`] is the client's side.

use super::AskEvent;
use serde_json::{json, Value};

/// What a client asked of the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// `initialize`.
    Initialize,
    /// `session/new`.
    NewSession,
    /// `session/load`: the session to go on with, if the client named one.
    LoadSession { session: Option<String> },
    /// `session/prompt`: the session it is for, if named, and the prompt's text blocks,
    /// one per line.
    Prompt { session: Option<String>, task: String },
    /// `session/cancel` (a notification: it has no answer).
    Cancel,
    /// A method the agent does not know.
    Other(String),
}

/// A client's message: its request, and its id when it wants an answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Incoming {
    pub id: Option<Value>,
    pub request: Request,
}

/// One line from the client. `None`: not JSON, or not a request (a response, say), so
/// nothing to do.
pub fn parse(line: &str) -> Option<Incoming> {
    let m: Value = serde_json::from_str(line).ok()?;
    let method = m["method"].as_str()?;
    let p = &m["params"];
    let session = || p["sessionId"].as_str().map(str::to_owned);
    let request = match method {
        "initialize" => Request::Initialize,
        "session/new" => Request::NewSession,
        "session/load" => Request::LoadSession { session: session() },
        "session/prompt" => {
            let task: Vec<&str> = p["prompt"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect();
            Request::Prompt { session: session(), task: task.join("\n") }
        }
        "session/cancel" => Request::Cancel,
        other => Request::Other(other.to_owned()),
    };
    Some(Incoming { id: m.get("id").cloned(), request })
}

/// The answer to `initialize`: the protocol version, whether sessions can be loaded,
/// no sign-in methods, and the agent's name and version.
pub fn initialized(name: &str, version: &str, load_session: bool) -> Value {
    json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": load_session }, "authMethods": [],
            "agentInfo": { "name": name, "version": version } })
}

/// The answer to `session/new`.
pub fn session_opened(session: &str) -> Value {
    json!({ "sessionId": session })
}

/// The answer to `session/load`.
pub fn session_loaded() -> Value {
    Value::Null
}

/// The answer to `session/prompt` when the turn ended as the model ended it.
pub fn turn_ended() -> Value {
    json!({ "stopReason": "end_turn" })
}

/// The response to request `id`: its result, or an error with the agent's reason.
pub fn response(id: &Value, result: Result<Value, String>) -> Value {
    match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": e } }),
    }
}

/// The `session/update` notification that tells the client one event of the turn: a
/// piece of the answer, a tool call started (with its title) or ended (`completed`,
/// `failed`). Turn starts and ends are not updates: `None`.
pub fn update(session: &str, event: &AskEvent) -> Option<Value> {
    let u = match event {
        AskEvent::Text(t) => json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } }),
        AskEvent::Tool { id, title, status } if status == "started" => {
            json!({ "sessionUpdate": "tool_call", "toolCallId": id, "title": title, "status": "pending" })
        }
        AskEvent::Tool { id, status, .. } => json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status }),
        AskEvent::TurnStarted { .. } | AskEvent::TurnEnded { .. } => return None,
    };
    Some(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": session, "update": u } }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ask_event, AskProtocol};

    #[test]
    fn a_clients_lines_are_read_as_requests() {
        let read = |l: &str| parse(l).map(|i| (i.id, i.request));
        assert_eq!(read(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":1}}"#), Some((Some(json!(0)), Request::Initialize)));
        assert_eq!(read(r#"{"id":"a","method":"session/new","params":{"cwd":"/w"}}"#), Some((Some(json!("a")), Request::NewSession)));
        assert_eq!(
            read(r#"{"id":1,"method":"session/load","params":{"sessionId":"s"}}"#),
            Some((Some(json!(1)), Request::LoadSession { session: Some("s".into()) }))
        );
        assert_eq!(read(r#"{"id":1,"method":"session/load","params":{}}"#), Some((Some(json!(1)), Request::LoadSession { session: None })));
        // The prompt's text blocks, one per line; other blocks are left out.
        let prompt = r#"{"id":2,"method":"session/prompt","params":{"sessionId":"s","prompt":[{"type":"text","text":"a"},{"type":"image"},{"type":"text","text":"b"}]}}"#;
        assert_eq!(read(prompt), Some((Some(json!(2)), Request::Prompt { session: Some("s".into()), task: "a\nb".into() })));
        assert_eq!(read(r#"{"id":2,"method":"session/prompt","params":{}}"#), Some((Some(json!(2)), Request::Prompt { session: None, task: String::new() })));
        // A notification has no id; an id of null is still an id.
        assert_eq!(read(r#"{"method":"session/cancel","params":{"sessionId":"s"}}"#), Some((None, Request::Cancel)));
        assert_eq!(read(r#"{"id":null,"method":"x/y"}"#), Some((Some(Value::Null), Request::Other("x/y".into()))));
        // Not JSON, or a response: nothing to do.
        assert_eq!(read("not json"), None);
        assert_eq!(read(r#"{"id":3,"result":{}}"#), None);
        assert_eq!(read(r#"{"id":3,"method":7}"#), None);
    }

    #[test]
    fn the_agents_answers_are_acp_messages() {
        assert_eq!(
            initialized("cpt-agent", "1.2", true),
            json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": true }, "authMethods": [], "agentInfo": { "name": "cpt-agent", "version": "1.2" } })
        );
        assert_eq!(initialized("a", "1", false)["agentCapabilities"]["loadSession"], false);
        assert_eq!(session_opened("s"), json!({ "sessionId": "s" }));
        assert_eq!(session_loaded(), Value::Null);
        assert_eq!(turn_ended(), json!({ "stopReason": "end_turn" }));
        assert_eq!(response(&json!(4), Ok(Value::Null)), json!({ "jsonrpc": "2.0", "id": 4, "result": null }));
        assert_eq!(
            response(&json!("x"), Err("no such session".into())),
            json!({ "jsonrpc": "2.0", "id": "x", "error": { "code": -32000, "message": "no such session" } })
        );
    }

    #[test]
    fn a_turns_events_are_told_as_session_updates_the_client_reads_back() {
        let upd = |u: Value| json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s", "update": u } });
        let started = AskEvent::Tool { id: "c1".into(), title: "Write".into(), status: "started".into() };
        assert_eq!(update("s", &started), Some(upd(json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Write", "status": "pending" }))));
        for status in ["completed", "failed"] {
            let ended = AskEvent::Tool { id: "c1".into(), title: "Write".into(), status: status.into() };
            assert_eq!(update("s", &ended), Some(upd(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": status }))));
        }
        let text = AskEvent::Text("done".into());
        assert_eq!(update("s", &text), Some(upd(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "done" } }))));
        assert_eq!(update("s", &AskEvent::TurnStarted { index: 0 }), None);
        assert_eq!(update("s", &AskEvent::TurnEnded { index: 0, error: None }), None);
        // What the agent says, cpt ask reads back as the same events.
        for e in [started, text] {
            assert_eq!(ask_event::of(AskProtocol::Acp, &update("s", &e).unwrap()), [e]);
        }
        let ended = ask_event::of(AskProtocol::Acp, &update("s", &AskEvent::Tool { id: "c1".into(), title: String::new(), status: "failed".into() }).unwrap());
        assert_eq!(ended, [AskEvent::Tool { id: "c1".into(), title: "tool".into(), status: "failed".into() }]);
    }
}
