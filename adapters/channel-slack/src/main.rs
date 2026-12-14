//! `cpt-channel-slack`: the Slack backend of cpt's channels, a program that speaks
//! `cpt.channel/1` (schemas/cpt.channel-1.schema.json), outside the core: a label's
//! `kind = "slack"` runs it (from beside cpt), like any operator's program.
//! Install it beside cpt: `cargo install --path adapters/channel-slack`.
//!
//! cpt runs it once per call with a cleared environment and writes one request on stdin;
//! it answers one JSON object on stdout, or says what went wrong on stderr and exits 1.
//! * `CPT_CHANNEL_TOKEN`: the bot token (the compartment's secret the label names).
//! * `CPT_SLACK_API`: the API's base (default `https://slack.com/api`); set it in
//!   `<config>/channels.toml`, `[backend.slack] env = { CPT_SLACK_API = "..." }`.
//!
//! It only carries: cpt has decided what is sent before it is called, and checks what it
//! reads (whose words count, which thread).

use serde_json::{json, Value};
use std::io::Read;

/// The most pages one read of a place takes (Slack gives at most 200 messages a page).
const MAX_PAGES: usize = 10;

struct Slack {
    base: String,
    token: String,
    agent: ureq::Agent,
}

fn redact(s: &str, secret: &str) -> String {
    if secret.is_empty() {
        s.to_owned()
    } else {
        s.replace(secret, "<token>")
    }
}

impl Slack {
    fn call(&self, method: &str, body: &Value) -> Result<Value, String> {
        let mut resp = self
            .agent
            .post(&format!("{}/{method}", self.base))
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Content-Type", "application/json; charset=utf-8")
            .send_json(body)
            .map_err(|e| format!("slack {method}: {}", redact(&e.to_string(), &self.token)))?;
        if resp.status().as_u16() == 429 {
            let after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).unwrap_or("?").to_owned();
            return Err(format!("slack {method}: rate limited (retry after {after} s); read again next round"));
        }
        if !resp.status().is_success() {
            return Err(format!("slack {method}: HTTP {}", resp.status().as_u16()));
        }
        let v: Value = resp.body_mut().read_json().map_err(|e| format!("slack {method}: {e}"))?;
        if v["ok"] != true {
            return Err(format!("slack {method}: {}", v["error"].as_str().unwrap_or("not ok")));
        }
        Ok(v)
    }

    fn send(&self, to: &str, thread: Option<&str>, text: &str) -> Result<Value, String> {
        // Plain text: Slack reads `<!channel>`, `<url|label>` and the like as markup, so what
        // cpt sends is escaped as Slack asks (an LLM's words never ping everyone or hide a link).
        let mut body = json!({ "channel": to, "text": escape(text), "unfurl_links": false, "unfurl_media": false });
        if let Some(t) = thread {
            body["thread_ts"] = json!(t);
        }
        let v = self.call("chat.postMessage", &body)?;
        let ts = v["ts"].as_str().ok_or("slack chat.postMessage: no ts")?;
        Ok(json!({ "id": ts }))
    }

    fn read(&self, from: &str, thread: Option<&str>, since: Option<&str>) -> Result<Value, String> {
        let (method, mut body) = match thread {
            Some(t) => ("conversations.replies", json!({ "channel": from, "ts": t, "limit": 200 })),
            None => ("conversations.history", json!({ "channel": from, "limit": 200 })),
        };
        if let Some(s) = since {
            body["oldest"] = json!(s);
        }
        // Page through all of it: a busy place has more than one page between two reads.
        let mut all: Vec<Value> = Vec::new();
        let mut done = false;
        for _ in 0..MAX_PAGES {
            let v = self.call(method, &body)?;
            all.extend(v["messages"].as_array().cloned().unwrap_or_default());
            match v["response_metadata"]["next_cursor"].as_str().filter(|c| !c.is_empty()) {
                Some(next) if v["has_more"] == true => body["cursor"] = json!(next),
                _ => {
                    done = true;
                    break;
                }
            }
        }
        // A place's history comes newest first: what is left unread is the oldest after
        // `since`, and a cursor past what was read would skip it for good. Say so instead.
        if !done && thread.is_none() {
            return Err(format!(
                "slack {method}: more than {} messages in {from} since the last read; not all of them could be read, so none are taken",
                MAX_PAGES * 200
            ));
        }
        let mut out: Vec<Value> = all
            .iter()
            .filter_map(|m| {
                let id = m["ts"].as_str()?.to_owned();
                let th = m["thread_ts"].as_str().filter(|t| *t != id).map(str::to_owned);
                Some(json!({
                    "id": id,
                    "user": m["user"].as_str().unwrap_or_default(),
                    "text": m["text"].as_str().unwrap_or_default(),
                    "thread": th,
                    "bot": m.get("bot_id").is_some_and(|b| !b.is_null()) || m["subtype"].as_str().is_some_and(|t| !PEOPLES.contains(&t)),
                }))
            })
            // Slack's oldest is exclusive, but say so ourselves; and a thread's first message
            // is in its replies too.
            .filter(|m| {
                let id = m["id"].as_str().unwrap_or_default();
                since.is_none_or(|s| ts_after(id, s)) && Some(id) != thread
            })
            .collect();
        out.sort_by(|a, b| {
            let (x, y) = (ts_key(a["id"].as_str().unwrap_or_default()), ts_key(b["id"].as_str().unwrap_or_default()));
            x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
        });
        // Where the next read continues: the last message, else where it already was, else
        // now in Slack's own ts (a first read of an empty place: what comes later is news).
        let cursor = out.last().and_then(|m| m["id"].as_str().map(str::to_owned)).or_else(|| since.map(str::to_owned)).unwrap_or_else(now_ts);
        Ok(json!({ "messages": out, "cursor": cursor }))
    }
}

/// Subtypes of messages a person wrote (a file with words, a reply also sent to the
/// channel, `/me`); every other subtype (bots, joins, edits) is not a person's words.
const PEOPLES: &[&str] = &["file_share", "thread_broadcast", "me_message"];

/// `text` as Slack's plain text: `&`, `<` and `>` escaped.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The API's base: https, or http on this machine (tests, a local proxy). The token goes there,
/// so it is checked as cpt checks every API base (`cpt_client::endpoint`).
fn api_base(b: &str) -> Result<String, String> {
    match cpt_client::endpoint::api_base(b) {
        Ok(()) => Ok(b.trim_end_matches('/').to_owned()),
        Err(why) => Err(format!("CPT_SLACK_API {b:?}: the token goes only to https, or to http on this machine: {why}")),
    }
}

/// Now, as Slack writes a message's ts.
fn now_ts() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}.000000")
}

fn ts_key(s: &str) -> f64 {
    s.parse().unwrap_or(0.0)
}

fn ts_after(a: &str, b: &str) -> bool {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x > y,
        _ => a > b,
    }
}

fn answer(req: &Value) -> Result<Value, String> {
    if req["schema"] != "cpt.channel/1" {
        return Err("expected a cpt.channel/1 request on stdin".into());
    }
    let token = std::env::var(cpt_client::env::CHANNEL_TOKEN)
        .ok()
        .filter(|t| !t.is_empty())
        .ok_or("a slack channel needs its token: name the compartment's secret in the label (token = \"...\") and set it with cpt secret set")?;
    let slack = Slack {
        base: api_base(&std::env::var("CPT_SLACK_API").ok().filter(|b| !b.is_empty()).unwrap_or_else(|| "https://slack.com/api".into()))?,
        agent: ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into(),
        token,
    };
    let s = |k: &str| req[k].as_str();
    match s("op") {
        Some("send") => slack.send(s("to").ok_or("send: no to")?, s("thread"), s("text").ok_or("send: no text")?),
        Some("read") => slack.read(s("from").ok_or("read: no from")?, s("thread"), s("since")),
        other => Err(format!("unknown op {other:?} (send, read)")),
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
    fn the_token_goes_only_to_https_or_to_this_machine() {
        assert!(api_base("https://slack.com/api").is_ok());
        assert!(api_base("http://127.0.0.1:9/api").is_ok());
        assert!(api_base("http://localhost").is_ok());
        assert!(api_base("http://slack.example/api").is_err());
        assert!(api_base("http://localhost:80@slack.example/api").is_err());
        assert!(api_base("http://localhost.slack.example/api").is_err());
        assert!(api_base("http://[::1]:9/api").is_ok());
        assert!(api_base("http://127.0.0.1.evil.example/api").is_err());
        assert!(api_base("ftp://x").is_err());
    }

    #[test]
    fn sent_text_cannot_ping_everyone_or_hide_a_link() {
        assert_eq!(escape("<!channel> see <https://e.example|here> & more"), "&lt;!channel&gt; see &lt;https://e.example|here&gt; &amp; more");
    }
}
