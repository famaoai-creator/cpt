//! The stdio side of a connector: an MCP server that offers tools and answers one call at a
//! time. The programs of `projects/` that are connectors share it.

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

/// The MCP protocol version answered when the client names none.
const PROTOCOL: &str = "2025-06-18";

/// A result that is one text, which is what most tools answer.
pub fn text(t: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }] })
}

/// Serve `tools` on stdin and stdout until either closes. `call` answers a tool with the MCP
/// result ([`text`]), or with the words of an `isError`.
pub fn serve(name: &str, version: &str, tools: Vec<Value>, call: impl FnMut(&str, &Value) -> Result<Value, String>) {
    serve_on(io::stdin().lock(), io::stdout(), name, version, tools, call);
}

fn serve_on(
    input: impl BufRead,
    mut out: impl Write,
    name: &str,
    version: &str,
    tools: Vec<Value>,
    mut call: impl FnMut(&str, &Value) -> Result<Value, String>,
) {
    for line in input.lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        // A notification asks for no answer.
        let Some(id) = msg.get("id").filter(|i| !i.is_null()) else { continue };
        let params = &msg["params"];
        let result = match msg["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({ "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": { "tools": {} }, "serverInfo": { "name": name, "version": version } })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools })),
            "tools/call" => {
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                Ok(call(params["name"].as_str().unwrap_or_default(), &args).unwrap_or_else(|e| {
                    let mut said = text(e);
                    said["isError"] = json!(true);
                    said
                }))
            }
            m => Err(json!({ "code": -32601, "message": format!("no method {m}") })),
        };
        let mut reply = json!({ "jsonrpc": "2.0", "id": id });
        match result {
            Ok(v) => reply["result"] = v,
            Err(e) => reply["error"] = e,
        }
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connector_answers_what_has_an_id_and_says_which_calls_failed() {
        let asked = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo","arguments":{"a":1}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"other"}}),
            json!({"jsonrpc":"2.0","id":5,"method":"resources/list"}),
        ];
        let input = asked.map(|v| v.to_string()).join("\n") + "\nnot json\n";
        let mut out = Vec::new();
        serve_on(input.as_bytes(), &mut out, "t", "1", vec![json!({"name":"echo"})], |name, a| match name {
            "echo" => Ok(text(a.to_string())),
            _ => Err("no".into()),
        });
        let said: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(said.iter().map(|v| v["id"].clone()).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert_eq!(said[0]["result"]["protocolVersion"], PROTOCOL);
        assert_eq!(said[1]["result"]["tools"][0]["name"], "echo");
        assert_eq!(said[2]["result"], text(r#"{"a":1}"#));
        assert_eq!((&said[3]["result"]["isError"], &said[3]["result"]["content"][0]["text"]), (&json!(true), &json!("no")));
        assert_eq!(said[4]["error"]["code"], -32601);
    }
}
