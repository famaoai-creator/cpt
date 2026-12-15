//! What an agent does during a `cpt ask` turn, in one closed vocabulary whatever its
//! protocol (`cpt.ask-event/1`): the wire of each [`AskProtocol`] is read here, beside the
//! protocols themselves, so the core and its readers never parse an agent's own messages.

pub mod acp_server;
pub mod rpc;

use crate::AskProtocol;
use serde_json::{json, Value};

/// One thing an agent did, as cpt tells it.
#[derive(Debug, Clone, PartialEq)]
pub enum AskEvent {
    TurnStarted {
        index: usize,
    },
    /// A piece of the agent's answer.
    Text(String),
    /// A tool call: its id, what it is (as the agent names it, one line), and how it
    /// stands (`started`, `completed`, `failed`).
    Tool {
        id: String,
        title: String,
        status: String,
    },
    TurnEnded {
        index: usize,
        error: Option<String>,
    },
}

/// The most of a tool's title an event carries, in characters.
pub const TITLE_MAX: usize = 200;

fn title_of(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(TITLE_MAX) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

impl AskEvent {
    /// As `cpt.ask-event/1`.
    pub fn json(&self) -> Value {
        match self {
            AskEvent::TurnStarted { index } => json!({ "schema": "cpt.ask-event/1", "event": "turn", "state": "started", "index": index }),
            AskEvent::Text(t) => json!({ "schema": "cpt.ask-event/1", "event": "text", "text": t }),
            AskEvent::Tool { id, title, status } => json!({ "schema": "cpt.ask-event/1", "event": "tool", "id": id, "title": title, "status": status }),
            AskEvent::TurnEnded { index, error } => json!({ "schema": "cpt.ask-event/1", "event": "turn", "state": "ended", "index": index, "error": error }),
        }
    }
}

/// The events in one message the agent sent (a notification, a stream-json line).
pub fn of(protocol: AskProtocol, message: &Value) -> Vec<AskEvent> {
    match protocol {
        AskProtocol::Acp => acp(message).into_iter().collect(),
        AskProtocol::CodexAppServer => codex(message).into_iter().collect(),
        AskProtocol::ClaudeStreamJson => claude(message),
    }
}

/// ACP `session/update`: the answer's text, and tool calls.
fn acp(v: &Value) -> Option<AskEvent> {
    if v["method"] != "session/update" {
        return None;
    }
    let u = &v["params"]["update"];
    let kind = u["sessionUpdate"].as_str()?;
    if kind == "agent_message_chunk" {
        return u["content"]["text"].as_str().map(|t| AskEvent::Text(t.to_owned()));
    }
    if kind != "tool_call" && kind != "tool_call_update" {
        return None;
    }
    let status = match u["status"].as_str() {
        Some("completed") => "completed",
        Some("failed") => "failed",
        _ if kind == "tool_call" => "started",
        _ => return None,
    };
    Some(AskEvent::Tool {
        id: u["toolCallId"].as_str().unwrap_or_default().to_owned(),
        title: title_of(u["title"].as_str().or(u["kind"].as_str()).unwrap_or("tool")),
        status: status.to_owned(),
    })
}

/// Codex app-server: the answer's deltas, and items that are tool calls (a command, a file
/// change, an MCP tool, a web search).
fn codex(v: &Value) -> Option<AskEvent> {
    let method = v["method"].as_str()?;
    if method == "item/agentMessage/delta" {
        return v["params"]["delta"].as_str().map(|t| AskEvent::Text(t.to_owned()));
    }
    let completed = match method {
        "item/started" => false,
        "item/completed" => true,
        _ => return None,
    };
    let item = &v["params"]["item"];
    let title = match item["type"].as_str()? {
        "commandExecution" => item["command"].as_str().map(str::to_owned).unwrap_or_else(|| "command".into()),
        "fileChange" => "file change".to_owned(),
        "mcpToolCall" => format!("{}:{}", item["server"].as_str().unwrap_or_default(), item["tool"].as_str().unwrap_or_default()),
        "webSearch" => "web search".to_owned(),
        _ => return None,
    };
    let failed = matches!(item["status"].as_str(), Some("failed" | "declined"));
    Some(AskEvent::Tool {
        id: item["id"].as_str().unwrap_or_default().to_owned(),
        title: title_of(&title),
        status: if !completed {
            "started"
        } else if failed {
            "failed"
        } else {
            "completed"
        }
        .to_owned(),
    })
}

/// Claude Code's stream-json: an assistant message's text and tool uses, a user message's
/// tool results.
fn claude(v: &Value) -> Vec<AskEvent> {
    let blocks = v["message"]["content"].as_array().cloned().unwrap_or_default();
    match v["type"].as_str() {
        Some("assistant") => blocks
            .iter()
            .filter_map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().map(|t| AskEvent::Text(t.to_owned())),
                Some("tool_use") => Some(AskEvent::Tool {
                    id: b["id"].as_str().unwrap_or_default().to_owned(),
                    title: title_of(b["name"].as_str().unwrap_or("tool")),
                    status: "started".to_owned(),
                }),
                _ => None,
            })
            .collect(),
        Some("user") => blocks
            .iter()
            .filter(|b| b["type"] == "tool_result")
            .map(|b| AskEvent::Tool {
                id: b["tool_use_id"].as_str().unwrap_or_default().to_owned(),
                title: String::new(),
                status: if b["is_error"] == true { "failed" } else { "completed" }.to_owned(),
            })
            .collect(),
        _ => vec![],
    }
}

/// The host refuses every incoming RPC request. Encode only a negative response.
pub fn decline(rid: &Value, m: &Value, v: &Value) -> Value {
    match m.as_str().unwrap_or_default() {
        // ACP: the reject option the agent offers, else no choice at all.
        "session/request_permission" => {
            let reject = v["params"]["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| o["kind"].as_str().is_some_and(|k| k.starts_with("reject")))
                .and_then(|o| o["optionId"].as_str());
            let outcome = match reject {
                Some(o) => json!({ "outcome": "selected", "optionId": o }),
                None => json!({ "outcome": "cancelled" }),
            };
            json!({ "jsonrpc": "2.0", "id": rid, "result": { "outcome": outcome } })
        }
        "mcpServer/elicitation/request" => json!({ "jsonrpc": "2.0", "id": rid, "result": { "action": "decline" } }),
        m if m.ends_with("requestApproval") => json!({ "jsonrpc": "2.0", "id": rid, "result": { "decision": "decline" } }),
        _ => json!({ "jsonrpc": "2.0", "id": rid, "error": { "code": -32601, "message": "cpt ask answers no requests" } }),
    }
}

pub fn done(protocol: AskProtocol, v: &Value) -> Result<bool, String> {
    if protocol != AskProtocol::CodexAppServer || v["method"] != "turn/completed" {
        return Ok(false);
    }
    let turn = &v["params"]["turn"];
    if turn["status"] == "interrupted" {
        return Err("the agent turn was interrupted; check the work before retrying".into());
    }
    if turn["status"] == "failed" {
        return Err(turn["error"]["message"].as_str().unwrap_or("the turn failed").to_owned());
    }
    Ok(true)
}

/// One turn's task over stream-json. Stream-json has no cancel cpt sends (see
/// [`rpc::Kind::cancel`] for the others): Claude Code's `control_request` interrupt is not in
/// its documented command-line interface and is not checked, so a turn cut by the host ends by
/// the host's close of the agent.
pub fn stream_input(task: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": task } })
}

pub fn stream_line(v: &Value, conversation: &mut Option<String>, on: &mut dyn FnMut(AskEvent)) -> Option<Result<String, String>> {
    if let Some(id) = v["session_id"].as_str() {
        *conversation = Some(id.to_owned());
    }
    for e in of(AskProtocol::ClaudeStreamJson, v) {
        on(e);
    }
    (v["type"] == "result").then(|| if v["is_error"] == true { Err(stream_json_error(v)) } else { Ok(v["result"].as_str().unwrap_or_default().to_owned()) })
}

/// What a failed stream-json turn says: the agent's own text when it gives one (some
/// failures come with subtype "success" and the reason in `result`), else its subtype.
fn stream_json_error(v: &Value) -> String {
    let subtype = v["subtype"].as_str().unwrap_or("error");
    match v["result"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) if subtype != "success" => format!("{subtype}: {t}"),
        Some(t) => t.to_owned(),
        None => format!("the turn failed ({subtype})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acp_update(u: Value) -> Value {
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s", "update": u } })
    }

    #[test]
    fn what_an_agent_does_is_said_in_one_vocabulary_whatever_its_protocol() {
        // ACP: text, a tool call, its end; a plan says nothing.
        assert_eq!(
            of(AskProtocol::Acp, &acp_update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "hi" } }))),
            [AskEvent::Text("hi".into())]
        );
        let started =
            of(AskProtocol::Acp, &acp_update(json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Read  a.md\n", "status": "pending" })));
        assert_eq!(started, [AskEvent::Tool { id: "c1".into(), title: "Read a.md".into(), status: "started".into() }]);
        let done = of(AskProtocol::Acp, &acp_update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed" })));
        assert_eq!(done[0].json()["status"], "completed");
        assert!(of(AskProtocol::Acp, &acp_update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress" }))).is_empty());
        assert!(of(AskProtocol::Acp, &acp_update(json!({ "sessionUpdate": "plan" }))).is_empty());
        // Codex: a delta; a command, started then failed; its own messages are not tools.
        let item = |m: &str, i: Value| json!({ "method": m, "params": { "item": i } });
        assert_eq!(of(AskProtocol::CodexAppServer, &json!({ "method": "item/agentMessage/delta", "params": { "delta": "x" } })), [AskEvent::Text("x".into())]);
        let c = &of(AskProtocol::CodexAppServer, &item("item/started", json!({ "type": "commandExecution", "id": "i1", "command": "ls -la" })))[0];
        assert_eq!(c.json(), json!({ "schema": "cpt.ask-event/1", "event": "tool", "id": "i1", "title": "ls -la", "status": "started" }));
        let f = &of(AskProtocol::CodexAppServer, &item("item/completed", json!({ "type": "commandExecution", "id": "i1", "status": "failed" })))[0];
        assert_eq!(f.json()["status"], "failed");
        assert!(of(AskProtocol::CodexAppServer, &item("item/completed", json!({ "type": "agentMessage", "id": "i2" }))).is_empty());
        // Claude Code's stream-json: text and a tool use; then the tool's result.
        let a = of(
            AskProtocol::ClaudeStreamJson,
            &json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "hi" }, { "type": "tool_use", "id": "t1", "name": "Bash" }] } }),
        );
        assert_eq!(a, [AskEvent::Text("hi".into()), AskEvent::Tool { id: "t1".into(), title: "Bash".into(), status: "started".into() }]);
        let u = of(
            AskProtocol::ClaudeStreamJson,
            &json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "is_error": true }] } }),
        );
        assert_eq!(u[0].json()["status"], "failed");
        // A long title is cut, on a character.
        let long = &of(AskProtocol::Acp, &acp_update(json!({ "sessionUpdate": "tool_call", "toolCallId": "x", "title": "あ".repeat(500) })))[0];
        assert_eq!(long.json()["title"].as_str().unwrap().chars().count(), TITLE_MAX + 1);
        assert_eq!(AskEvent::TurnEnded { index: 0, error: None }.json()["state"], "ended");
    }

    #[test]
    fn transport_never_accepts_an_incoming_permission_or_mixes_turn_protocols() {
        let req = json!({"params":{"options":[{"kind":"allow_once","optionId":"yes"}]}});
        let m = json!("session/request_permission");
        assert_eq!(decline(&json!(1), &m, &req)["result"]["outcome"]["outcome"], "cancelled");
        let failure = json!({"method":"turn/completed","params":{"turn":{"status":"failed"}}});
        assert!(done(AskProtocol::CodexAppServer, &failure).is_err());
        assert!(!done(AskProtocol::Acp, &failure).unwrap());
        let stopped = json!({"method":"turn/completed","params":{"turn":{"status":"interrupted"}}});
        assert!(done(AskProtocol::CodexAppServer, &stopped).is_err());
        let mut id = None;
        let final_line = json!({"type":"result","session_id":"s","result":"done"});
        assert_eq!(stream_line(&final_line, &mut id, &mut |_| {}), Some(Ok("done".into())));
        assert_eq!(id.as_deref(), Some("s"));
    }
}
