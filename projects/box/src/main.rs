#![forbid(unsafe_code)]
//! `cpt-box`: the read-only Box connector, an MCP server over stdio (see the crate's lib).
use cpt_box::{call, grant_of, tools, Client, Dir, Https, Transport};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn answer(id: &Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn serve<T: Transport>(c: Result<Client<T>, String>) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").filter(|i| !i.is_null()).cloned() else { continue };
        let reply = match msg["method"].as_str().unwrap_or_default() {
            "initialize" => answer(
                &id,
                json!({ "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": { "tools": {} },
                        "serverInfo": { "name": "cpt-box", "version": env!("CARGO_PKG_VERSION") } }),
            ),
            "ping" => answer(&id, json!({})),
            "tools/list" => answer(&id, json!({ "tools": tools() })),
            "tools/call" => {
                let args = msg["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
                let r = c.as_ref().map_err(Clone::clone).and_then(|c| call(c, msg["params"]["name"].as_str().unwrap_or_default(), &args));
                match r {
                    Ok(v) => answer(&id, json!({ "content": [{ "type": "text", "text": v.to_string() }], "structuredContent": v })),
                    Err(e) => answer(&id, json!({ "content": [{ "type": "text", "text": e }], "isError": true })),
                }
            }
            m => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("no method {m}") } }).to_string(),
        };
        if writeln!(stdout, "{reply}").and_then(|_| stdout.flush()).is_err() {
            break;
        }
    }
}

fn main() {
    let folders = grant_of(&std::env::var("CPT_BOX_FOLDERS").unwrap_or_default());
    // The transport: Box's API (the default), or a folder of this machine that answers like
    // it (`dir:<absolute path>`, for tests and a dry run).
    match std::env::var("CPT_BOX_TRANSPORT").ok().as_deref().unwrap_or("https") {
        "https" => {
            let token = std::env::var("CPT_BOX_TOKEN").ok().filter(|t| !t.trim().is_empty());
            let c = token
                .ok_or_else(|| "no Box token (CPT_BOX_TOKEN, from the compartment's secret box: cpt secret set <compartment> box)".to_owned())
                .and_then(|t| folders.map(|f| Client { transport: Https::new(t), folders: f }));
            serve(c);
        }
        dir if dir.starts_with("dir:/") => serve(folders.map(|f| Client { transport: Dir::new(&dir[4..]), folders: f })),
        other => serve::<Dir>(Err(format!("CPT_BOX_TRANSPORT {other:?}: https, or dir:<absolute path>"))),
    }
}
