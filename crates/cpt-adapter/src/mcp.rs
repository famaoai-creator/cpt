//! The JSON-RPC messages cpt sends to and reads from a program on its stdio: an MCP server
//! (`initialize` with [`MCP_PROTOCOL_VERSION`], `notifications/initialized`, `tools/list`,
//! `tools/call`), or another JSON-RPC program the host talks to the same way. Data only: the
//! host (`cpt::stdio_rpc`) starts the program, writes and reads the lines, bounds them and
//! keeps the deadlines.
//!
//! This is the one place that spells MCP's protocol version and these message shapes.

use serde_json::{json, Value};

/// The MCP protocol version cpt asks for as a client and answers with as a server when the
/// client names none.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// JSON-RPC's "method not found": how cpt declines a request it does not serve.
pub const METHOD_NOT_FOUND: i64 = -32601;

/// The notification a client sends once `initialize` was answered.
pub const INITIALIZED: &str = "notifications/initialized";

/// A request with `id`.
pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

/// A notification (no id, no params).
pub fn notification(method: &str) -> Value {
    json!({ "jsonrpc": "2.0", "method": method })
}

/// The params of an MCP `initialize` request from `client` at `version`.
pub fn initialize(client: &str, version: &str) -> Value {
    json!({ "protocolVersion": MCP_PROTOCOL_VERSION, "capabilities": {}, "clientInfo": { "name": client, "version": version } })
}

/// The params of a `tools/call` request.
pub fn tools_call(name: &str, arguments: &Value) -> Value {
    json!({ "name": name, "arguments": arguments })
}

/// The answer to a request of the other side's, with `id`, that cpt does not serve.
pub fn no_such_method(id: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": METHOD_NOT_FOUND, "message": "cpt answers no requests" } })
}

/// One message read from the other side.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// An answer (a result or an error) to the request with `id`: the whole message.
    Response { id: Value, message: Value },
    /// A request of the other side's, which waits for an answer.
    Request { id: Value },
    /// A notification, or a message that is none of the above.
    Other,
}

/// What one line says; `None` when it is not a JSON object (a program's stray output).
pub fn read(line: &[u8]) -> Option<Incoming> {
    let v: Value = serde_json::from_slice(line).ok()?;
    if !v.is_object() {
        return None;
    }
    Some(match (v.get("id").filter(|id| !id.is_null()).cloned(), v.get("method").is_some()) {
        (Some(id), true) => Incoming::Request { id },
        (Some(id), false) => Incoming::Response { id, message: v },
        (None, _) => Incoming::Other,
    })
}

/// A response's result, or its error's message.
pub fn result(message: &Value) -> Result<Value, String> {
    match message.get("error") {
        Some(e) => Err(e["message"].as_str().unwrap_or("error").to_owned()),
        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
    }
}

/// The tool and arguments of a `tools/call` request (`""` and `{}` where it names none);
/// `None` for any other message.
pub fn tool_call(msg: &Value) -> Option<(&str, Value)> {
    (msg.get("method").and_then(Value::as_str) == Some("tools/call")).then(|| {
        let p = &msg["params"];
        (p["name"].as_str().unwrap_or_default(), p.get("arguments").cloned().unwrap_or_else(|| json!({})))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_jsonrpc_two_and_initialize_names_the_one_version() {
        assert_eq!(request(3, "tools/list", json!({})), json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {} }));
        assert_eq!(notification(INITIALIZED), json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        let init = initialize("cpt", "1.2");
        assert_eq!(init["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert_eq!(init["clientInfo"], json!({ "name": "cpt", "version": "1.2" }));
        assert_eq!(tools_call("t", &json!({ "a": 1 })), json!({ "name": "t", "arguments": { "a": 1 } }));
        assert_eq!(no_such_method(&json!(7))["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(no_such_method(&json!("x"))["id"], "x");
    }

    #[test]
    fn a_line_is_a_response_a_request_or_something_else() {
        let resp = br#"{"jsonrpc":"2.0","id":2,"result":{"ok":true}}"#;
        let Some(Incoming::Response { id, message }) = read(resp) else { panic!("a response") };
        assert_eq!((id, result(&message)), (json!(2), Ok(json!({ "ok": true }))));
        // A request of the server's carries an id too: it is not an answer, whatever its id.
        assert_eq!(read(br#"{"id":2,"method":"sampling/createMessage"}"#), Some(Incoming::Request { id: json!(2) }));
        assert_eq!(read(br#"{"method":"notifications/progress"}"#), Some(Incoming::Other));
        assert_eq!(read(br#"{"id":null,"result":1}"#), Some(Incoming::Other));
        for junk in [&b"starting..."[..], b"[1]", b"", b"\xff\xfe"] {
            assert_eq!(read(junk), None);
        }
        assert_eq!(result(&json!({ "id": 1, "error": { "code": -1, "message": "no" } })), Err("no".into()));
        assert_eq!(result(&json!({ "id": 1, "error": {} })), Err("error".into()));
        assert_eq!(result(&json!({ "id": 1 })), Ok(Value::Null));
    }

    #[test]
    fn a_tool_call_is_read_with_its_defaults() {
        assert_eq!(tool_call(&json!({ "method": "tools/call", "params": { "name": "x", "arguments": { "a": 1 } } })), Some(("x", json!({ "a": 1 }))));
        assert_eq!(tool_call(&json!({ "method": "tools/call" })), Some(("", json!({}))));
        assert_eq!(tool_call(&json!({ "method": "tools/list" })), None);
        assert_eq!(tool_call(&json!({ "result": {} })), None);
    }
}
