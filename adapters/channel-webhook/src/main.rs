#![forbid(unsafe_code)]
//! `cpt-channel-webhook`: the signed webhook backend of cpt's channels, a program that speaks
//! `cpt.channel/1` (schemas/cpt.channel-1.schema.json), outside the core: a label's
//! `kind = "webhook"` runs it (from beside cpt), like any operator's program.
//! Install it beside cpt: `cargo install --path adapters/channel-webhook`.
//!
//! cpt runs it once per call with a cleared environment and writes one request on stdin;
//! it answers one JSON object on stdout, or says what went wrong on stderr and exits 1.
//! * `to`: the receiver's URL, one the label's channel lists.
//! * `CPT_CHANNEL_TOKEN`: the secret shared with the receiver (the compartment's secret the
//!   label names). It signs what is posted and is never posted itself.
//!
//! It posts `cpt.webhook/1` (schemas/cpt.webhook-1.schema.json beside this program); what the
//! receiver checks is in README.md. It only carries: cpt decided what is sent, and cpt posts
//! again what may not have arrived. It never reads.

use serde_json::{json, Value};
use std::io::Read;

/// The shortest secret taken: whoever sees one signed post can try secrets against it.
const MIN_SECRET: usize = 32;
/// The most of the receiver's answer that is read.
const MAX_ANSWER: u64 = 64 << 10;
/// The longest id kept from the receiver (as cpt takes a receipt).
const MAX_ID: usize = 200;

/// What the receiver makes again from the time and the bytes it got.
fn sign(secret: &str, timestamp: i64, body: &str) -> String {
    cpt_client::hmac_sha256_hex(secret.as_bytes(), format!("{timestamp}.{body}").as_bytes())
}

fn send(req: &Value, secret: &str) -> Result<Value, String> {
    let s = |k: &str| req[k].as_str().filter(|v| !v.is_empty()).ok_or_else(|| format!("send: no {k}"));
    let (to, text) = (s("to")?, s("text")?);
    cpt_client::endpoint::api_base(to).map_err(|why| format!("webhook to {to:?}: what cpt sends goes there, so {why}"))?;
    // cpt's own words (questions to the person) come without an id, and nobody answers here.
    let id =
        s("delivery_id").map_err(|_| "a webhook channel carries envelopes only: they have a delivery_id (cpt's own questions do not: leave out questions)")?;
    let body = json!({ "schema": "cpt.webhook/1", "delivery_id": id, "to": to, "thread": req["thread"], "text": text }).to_string();
    let timestamp = cpt_client::now_unix();
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(30))).max_redirects(0).http_status_as_error(false).build().into();
    let mut resp = agent
        .post(to)
        .header("Content-Type", "application/json")
        .header("X-Cpt-Delivery-Id", id)
        .header("X-Cpt-Timestamp", timestamp.to_string())
        .header("X-Cpt-Signature", format!("sha256={}", sign(secret, timestamp, &body)))
        .send(&body)
        .map_err(|e| format!("webhook: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("webhook: the receiver answered HTTP {}", resp.status().as_u16()));
    }
    // It has it: an answer that names no usable id does not undo that.
    let answer: Value = resp.body_mut().with_config().limit(MAX_ANSWER).read_json().unwrap_or(Value::Null);
    let receipt = answer["id"].as_str().filter(|r| cpt_client::name::word_ok(r, MAX_ID)).unwrap_or(id);
    Ok(json!({ "id": receipt }))
}

fn answer(req: &Value) -> Result<Value, String> {
    if req["schema"] != "cpt.channel/1" {
        return Err("expected a cpt.channel/1 request on stdin".into());
    }
    match req["op"].as_str() {
        Some("send") => {
            let secret = std::env::var(cpt_client::env::CHANNEL_TOKEN).unwrap_or_default();
            if secret.len() < MIN_SECRET {
                return Err(format!(
                    "a webhook channel signs with a secret of at least {MIN_SECRET} characters: make one (openssl rand -hex 32), name it in the label (token = \"...\"), set it with cpt secret set, and give it to the receiver"
                ));
            }
            send(req, &secret)
        }
        Some("read") => Err("a webhook channel only sends (leave out listen and questions)".into()),
        other => Err(format!("unknown op {other:?} (send)")),
    }
}

fn main() {
    let mut input = String::new();
    let out = std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| e.to_string())
        .and_then(|_| serde_json::from_str::<Value>(&input).map_err(|e| format!("the request is not JSON: {e}")))
        .and_then(|req| answer(&req));
    match out {
        Ok(v) => println!("{v}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_is_hmac_sha256_of_the_time_and_the_body() {
        // printf '1700000000.{"a":1}' | openssl dgst -sha256 -hmac 0123456789abcdef0123456789abcdef
        assert_eq!(sign("0123456789abcdef0123456789abcdef", 1_700_000_000, "{\"a\":1}"), "f05f2539e3ae1c49aec5f8cfdad75ef6b06480b133973ffbb7ec9e18827af177");
    }
}
