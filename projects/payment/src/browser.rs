//! Ask the existing Browser Bridge only for a fresh tab. Never take a URL from a slip.
use super::{Cpt, Result, SITE};
use serde_json::{json, Value};
use std::time::Duration;

pub fn tab(session: &str) -> Result<Value> {
    let uuid = session.strip_prefix("bcs-").ok_or("invalid_bridge_session")?;
    if uuid.len() != 36 || !uuid.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }) {
        return Err("invalid_bridge_session");
    }
    Ok(json!({"session":session,"op":"open_tab","url":SITE,"wait_seconds":0}))
}

pub fn request(cpt: &Cpt, scope: &str, args: Value) -> Value {
    let unknown = json!({"status":"check_act_before_retry"});
    let Ok(response) = cpt.call_within(
        &["act", "request", scope, "--tool", "browser-bridge:bridge_step", "--args", &args.to_string()],
        "cpt.act-request/1",
        65536,
        Duration::from_secs(60),
    ) else {
        return unknown;
    };
    let v = response.value;
    let Some(id) = v["act"].as_str().filter(|s| s.strip_prefix(scope).and_then(|s| s.strip_prefix('/')).is_some_and(cpt_client::name::ok)) else {
        return unknown;
    };
    let status = if response.held && v["done"] == false {
        "pending"
    } else if response.held && v["done"] == true && v["outcome"] == "ok" {
        "check_tab"
    } else {
        "check_act_before_retry"
    };
    json!({"status":status,"act":id})
}
