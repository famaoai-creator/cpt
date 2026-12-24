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

/// The modern per-request MCP protocol version supported by `cpt mcp --external`.
pub const MCP_MODERN_PROTOCOL_VERSION: &str = "2026-07-28";

/// The MCP Skills extension identifier.
pub const MCP_SKILLS_EXTENSION: &str = "io.modelcontextprotocol/skills";

/// Namespaced `_meta` key carrying the per-request protocol version in modern MCP.
pub const MCP_META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";

/// Namespaced `_meta` key carrying per-request client capabilities in modern MCP.
pub const MCP_META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

/// Namespaced `_meta` key carrying a server's name and version in every modern result.
pub const MCP_META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// Why a request's `_meta` protocol version cannot be served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadVersion {
    /// A version cpt does not serve: the client is told which it does, and may ask again.
    Unsupported(String),
    NotText,
}

impl BadVersion {
    /// The JSON-RPC error (MCP's `UnsupportedProtocolVersion` for a version not served).
    pub fn error(&self) -> Value {
        match self {
            BadVersion::Unsupported(requested) => json!({
                "code": -32022,
                "message": "Unsupported protocol version",
                "data": { "supported": [MCP_MODERN_PROTOCOL_VERSION], "requested": requested },
            }),
            BadVersion::NotText => json!({ "code": -32602, "message": format!("{MCP_META_PROTOCOL_VERSION} must be a string") }),
        }
    }
}

/// Validate optional modern per-request `_meta` protocol version on `msg`.
/// Returns `Ok(true)` for modern `2026-07-28`, `Ok(false)` when no modern version header is
/// present (legacy `2025-06-18` request), or `Err(...)` for an unsupported/malformed version.
pub fn validate_modern_meta(msg: &Value) -> Result<bool, BadVersion> {
    match msg.get("params").and_then(|p| p.get("_meta")).and_then(|m| m.get(MCP_META_PROTOCOL_VERSION)) {
        None => Ok(false),
        Some(v) => match v.as_str() {
            Some(MCP_MODERN_PROTOCOL_VERSION) => Ok(true),
            Some(other) => Err(BadVersion::Unsupported(other.to_owned())),
            None => Err(BadVersion::NotText),
        },
    }
}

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

/// A notification with `params`.
pub fn notification_with(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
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

/// One message read from the other side. Each carries the whole message.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// An answer (a result or an error) to the request with `id`.
    Response { id: Value, message: Value },
    /// A request of the other side's, which waits for an answer to `id`.
    Request { id: Value, message: Value },
    /// A notification: a method, and no id to answer.
    Notification { message: Value },
    /// A message that is none of the above.
    Other,
}

/// What one line says; `None` when it is not a JSON object (a program's stray output).
pub fn read(line: &[u8]) -> Option<Incoming> {
    let v: Value = serde_json::from_slice(line).ok()?;
    if !v.is_object() {
        return None;
    }
    Some(match (v.get("id").filter(|id| !id.is_null()).cloned(), v.get("method").is_some()) {
        (Some(id), true) => Incoming::Request { id, message: v },
        (Some(id), false) => Incoming::Response { id, message: v },
        (None, true) => Incoming::Notification { message: v },
        (None, false) => Incoming::Other,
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

/// Under `_meta` of a failed tool result from cpt's servers: the kind of the error, the
/// `kind` of `cpt.error/1` (`refused`, `gate`, `budget`, `people_only`, `usage`, `not_found`,
/// `audit_log`, `error`), for a client to act on without reading the words.
pub const MCP_META_ERROR_KIND: &str = "cpt/kind";

/// Under `_meta` of a failed tool result: the `seq` of the audit line cpt left about the
/// failure (a call it crashed on).
pub const MCP_META_AUDIT_SEQ: &str = "cpt/audit_seq";

/// A tool's answer: its text.
pub fn tool_text(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

/// A tool's failure: the text as before, and under `_meta` its kind and (if one was left)
/// the audit line about it.
pub fn tool_error(text: &str, kind: &str, audit_seq: Option<u64>) -> Value {
    let mut meta = serde_json::Map::new();
    meta.insert(MCP_META_ERROR_KIND.into(), kind.into());
    if let Some(seq) = audit_seq {
        meta.insert(MCP_META_AUDIT_SEQ.into(), seq.into());
    }
    json!({ "content": [{ "type": "text", "text": text }], "isError": true, "_meta": meta })
}

/// Why a line is not one JSON-RPC message cpt can decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unclassified {
    /// Not JSON (or not UTF-8).
    NotJson,
    /// A JSON-RPC batch (an array): each message must come on its own line.
    Batch,
    /// JSON, but not an object.
    NotObject,
    /// An object with the same key twice, at any depth: two readers could take different ones.
    DuplicateKey,
    /// An `id` that is a number but not an integer of 64 bits (`1.5`, `1e2`, or one too large,
    /// which is read as a float): read again it may not be the number the sender wrote, so
    /// its answer would not find the request. JSON-RPC says an id SHOULD NOT have a fraction.
    Id,
}

/// JSON-RPC's error code for a line that is not JSON.
pub const PARSE_ERROR: i64 = -32700;
/// JSON-RPC's error code for JSON that is not a request it takes (a batch, not an object, a
/// key twice, an id that is not an integer).
pub const INVALID_REQUEST: i64 = -32600;

impl Unclassified {
    /// The JSON-RPC error code to answer it with.
    pub fn code(self) -> i64 {
        match self {
            Unclassified::NotJson => PARSE_ERROR,
            Unclassified::Batch | Unclassified::NotObject | Unclassified::DuplicateKey | Unclassified::Id => INVALID_REQUEST,
        }
    }
}

impl std::fmt::Display for Unclassified {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Unclassified::NotJson => "the line is not JSON",
            Unclassified::Batch => "the line is a JSON-RPC batch: send each message on a line of its own",
            Unclassified::NotObject => "the line is not a JSON object",
            Unclassified::DuplicateKey => "the line has a key twice in one object",
            Unclassified::Id => "the message's id is a number that is not an integer of at most 64 bits: use a string or a smaller integer",
        })
    }
}

/// The one JSON-RPC message a line carries: a JSON object with no key twice in any object,
/// and an `id`, if it is a number, that is an integer of 64 bits. Whoever relays the line
/// passes on this value (serialized again), never the line itself, so what was decided is
/// what the other side reads. Serialized again, a number may be written otherwise (`1e2` as
/// `100.0`; an integer beyond 64 bits as a float, losing digits): what was decided is still
/// what is passed on, but an id must come back as it was sent, so such an id is refused.
pub fn message(line: &[u8]) -> Result<Value, Unclassified> {
    let v = match serde_json::from_slice::<Strict>(line) {
        Ok(Strict(v)) => v,
        Err(e) if e.is_data() => return Err(Unclassified::DuplicateKey),
        Err(_) => return Err(Unclassified::NotJson),
    };
    match v {
        Value::Object(ref o) => match o.get("id") {
            Some(Value::Number(n)) if !(n.is_i64() || n.is_u64()) => Err(Unclassified::Id),
            _ => Ok(v),
        },
        Value::Array(_) => Err(Unclassified::Batch),
        _ => Err(Unclassified::NotObject),
    }
}

/// A JSON value read with every object's keys distinct ([`message`]).
struct Strict(Value);

impl<'de> serde::Deserialize<'de> for Strict {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> serde::de::Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                // The key is not repeated back: it is the other side's text.
                return Err(serde::de::Error::custom("a key twice in one object"));
            }
            let Strict(v) = map.next_value()?;
            object.insert(key, v);
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_tool_result_keeps_its_text_and_says_its_kind_under_meta() {
        assert_eq!(tool_text("ok"), json!({ "content": [{ "type": "text", "text": "ok" }], "isError": false }));
        assert_eq!(
            tool_error("the gate refuses it", "gate", None),
            json!({ "content": [{ "type": "text", "text": "the gate refuses it" }], "isError": true, "_meta": { "cpt/kind": "gate" } })
        );
        assert_eq!(tool_error("x", "error", Some(41))["_meta"], json!({ "cpt/kind": "error", "cpt/audit_seq": 41 }));
    }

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
        let req = br#"{"id":2,"method":"sampling/createMessage"}"#;
        assert_eq!(read(req), Some(Incoming::Request { id: json!(2), message: serde_json::from_slice(req).unwrap() }));
        let note = br#"{"method":"notifications/progress","params":{"p":1}}"#;
        assert_eq!(read(note), Some(Incoming::Notification { message: serde_json::from_slice(note).unwrap() }));
        // An id of null is no id: a notification, or nothing cpt answers or waits for.
        assert!(matches!(read(br#"{"id":null,"method":"m"}"#), Some(Incoming::Notification { .. })));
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

    #[test]
    fn a_line_is_one_json_object_or_it_is_not_classified() {
        let call = br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"send","arguments":{"n":1.5,"z":null,"a":[true,-1]}}}"#;
        let v = message(call).unwrap();
        assert_eq!(v, serde_json::from_slice::<Value>(call).unwrap());
        assert_eq!(tool_call(&v).map(|(t, _)| t), Some("send"));
        // A batch carries a tools/call the bridge would otherwise not see.
        let batch = br#"[{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"send"}}]"#;
        assert_eq!(message(batch), Err(Unclassified::Batch));
        assert_eq!(message(b"[]"), Err(Unclassified::Batch));
        for junk in [&b"starting..."[..], b"", b"{", b"\xff\xfe", b"{\"a\":1} {\"b\":2}"] {
            assert_eq!(message(junk), Err(Unclassified::NotJson), "{}", String::from_utf8_lossy(junk));
        }
        for scalar in [&b"1"[..], b"\"x\"", b"null", b"true"] {
            assert_eq!(message(scalar), Err(Unclassified::NotObject));
        }
        // serde_json would keep the last "method" and a connector might keep the first.
        let twice = br#"{"jsonrpc":"2.0","id":5,"method":"tools/list","method":"tools/call","params":{"name":"send"}}"#;
        assert_eq!(message(twice), Err(Unclassified::DuplicateKey));
        let deep = br#"{"id":6,"method":"tools/call","params":{"name":"search","name":"send"}}"#;
        assert_eq!(message(deep), Err(Unclassified::DuplicateKey));
        let in_array = br#"{"id":7,"params":{"arguments":{"l":[{"k":1,"k":2}]}}}"#;
        assert_eq!(message(in_array), Err(Unclassified::DuplicateKey));
        // The same key in two objects is fine.
        assert!(message(br#"{"a":{"k":1},"b":{"k":2}}"#).is_ok());
        // Too deep for serde_json is not JSON cpt reads.
        let deep = format!("{{\"a\":{}1{}}}", "[".repeat(200), "]".repeat(200));
        assert_eq!(message(deep.as_bytes()), Err(Unclassified::NotJson));
    }

    #[test]
    fn each_unclassified_line_has_its_json_rpc_code() {
        assert_eq!(Unclassified::NotJson.code(), -32700);
        for why in [Unclassified::Batch, Unclassified::NotObject, Unclassified::DuplicateKey, Unclassified::Id] {
            assert_eq!(why.code(), -32600, "{why}");
        }
    }

    /// An id comes back as it was sent, or the message is refused: one that is a number but
    /// not an integer of 64 bits (a fraction, an exponent, or too large, which serde_json
    /// reads as a float) could be written otherwise when it is serialized again.
    #[test]
    fn an_id_that_is_not_an_integer_of_64_bits_is_refused() {
        // `-0` too: serde_json reads it as the float -0.0.
        for id in ["1.5", "1.0", "1e2", "-0", "-0.0", "18446744073709551616", "-9223372036854775809", "123456789012345678901234567890"] {
            let line = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/list"}}"#);
            assert_eq!(message(line.as_bytes()), Err(Unclassified::Id), "{id}");
        }
        for id in ["0", "-1", "18446744073709551615", "-9223372036854775808", "\"1.5\"", "null"] {
            let line = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/list"}}"#);
            let v = message(line.as_bytes()).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(v["id"].to_string(), id, "the id is written back as it was sent");
        }
        // Only the message's own id: a number elsewhere is passed on as it is read.
        assert!(message(br#"{"id":1,"result":{"id":1.5}}"#).is_ok());
    }

    /// What serializing a message again does to its numbers, pinned: the value decided is
    /// the value passed on, but its text may differ from the sender's.
    #[test]
    fn numbers_are_written_again_as_serde_json_reads_them() {
        let line = br#"{"id":1,"params":{"a":1e2,"b":0.1,"c":-0,"d":1.0,"e":18446744073709551615,"f":123456789012345678901234567890,"g":2.5E-3,"h":-0.0}}"#;
        let again = message(line).unwrap().to_string();
        assert_eq!(again, r#"{"id":1,"params":{"a":100.0,"b":0.1,"c":-0.0,"d":1.0,"e":18446744073709551615,"f":1.2345678901234568e+29,"g":0.0025,"h":-0.0}}"#);
        // Read again, it is the same value: what was decided is what is passed on.
        assert_eq!(message(again.as_bytes()).unwrap(), message(line).unwrap());
    }

    #[test]
    fn modern_meta_accepts_only_2026_07_28_or_absent() {
        assert_eq!(validate_modern_meta(&json!({ "method": "ping" })), Ok(false));
        assert_eq!(validate_modern_meta(&json!({ "method": "ping", "params": { "_meta": {} } })), Ok(false));
        assert_eq!(
            validate_modern_meta(&json!({ "method": "server/discover", "params": { "_meta": { MCP_META_PROTOCOL_VERSION: MCP_MODERN_PROTOCOL_VERSION } } })),
            Ok(true)
        );
        assert!(validate_modern_meta(&json!({ "method": "ping", "params": { "_meta": { MCP_META_PROTOCOL_VERSION: MCP_PROTOCOL_VERSION } } })).is_err());
        assert!(validate_modern_meta(&json!({ "method": "ping", "params": { "_meta": { MCP_META_PROTOCOL_VERSION: "9999-01-01" } } })).is_err());
        assert!(validate_modern_meta(&json!({ "method": "ping", "params": { "_meta": { MCP_META_PROTOCOL_VERSION: 123 } } })).is_err());
    }
}
