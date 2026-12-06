//! A stdio MCP server that forwards to a remote (HTTP) one: how cpt gives a session a
//! connector whose URL or headers carry a company's secret (`{secret:<name>}`). The agent
//! starts `cpt __mcp-bridge <company>` like any stdio server; cpt fills the secrets in its
//! own memory and sends them only to that URL, so no value is written to a file the agent
//! reads or put in a program's environment.
//!
//! * Secrets go only to the configured origin: an SSE endpoint on another scheme, host or
//!   port is refused, redirects are not followed (they would carry the headers along), and
//!   a secret is not sent over plain `http://` except to this machine.
//! * Error texts given back to the agent have every secret value taken out.
//!
//! Both transports: streamable HTTP (`type = "http"`, the default: one POST per message,
//! answered with JSON or an event stream; `Mcp-Session-Id` kept) and the older SSE one
//! (`type = "sse"`: a GET stream that names the endpoint to POST to and carries the replies).

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

/// The remote transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Http,
    Sse,
}

impl Transport {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "" | "http" | "streamable-http" | "streamable_http" => Ok(Transport::Http),
            "sse" => Ok(Transport::Sse),
            t => Err(format!("connector type '{t}': cpt bridges http and sse")),
        }
    }
}

/// The most of one event's data kept (larger events are dropped).
const EVENT_LIMIT: usize = 16 << 20;

/// The data of each event in an event stream, in order (`data:` lines joined by newlines).
pub fn sse_events(r: impl Read, mut each: impl FnMut(Option<&str>, &str) -> bool) {
    let mut event: Option<String> = None;
    let mut data = String::new();
    for line in BufReader::new(r).lines() {
        let Ok(line) = line else { break };
        let line = line.strip_suffix('\r').unwrap_or(&line);
        if line.is_empty() {
            if !data.is_empty() && !each(event.as_deref(), &data) {
                return;
            }
            event = None;
            data.clear();
        } else if let Some(v) = line.strip_prefix("data:") {
            if data.len() > EVENT_LIMIT {
                continue;
            }
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(v.strip_prefix(' ').unwrap_or(v));
        } else if let Some(v) = line.strip_prefix("event:") {
            event = Some(v.trim().to_owned());
        }
    }
    if !data.is_empty() {
        each(event.as_deref(), &data);
    }
}

/// A URL's scheme, host and port (the default port of its scheme when none is given).
pub fn origin(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next()?;
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || hostport.starts_with('[') && h.ends_with(']') => match p.parse() {
            Ok(p) => (h, p),
            Err(_) => (hostport, 0),
        },
        _ => (hostport, 0),
    };
    let port = if port != 0 { port } else if scheme == "https" { 443 } else if scheme == "http" { 80 } else { return None };
    Some((scheme, host.to_ascii_lowercase(), port))
}

/// Whether `url` may carry a secret: https, or http to this machine only.
pub fn may_carry_secret(url: &str) -> bool {
    match origin(url) {
        Some((s, _, _)) if s == "https" => true,
        Some((s, h, _)) if s == "http" => ["localhost", "127.0.0.1", "[::1]", "::1"].contains(&h.as_str()),
        _ => false,
    }
}

/// `text` with each of `secrets` replaced by `***`.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_owned();
    for v in secrets.iter().filter(|v| v.len() >= 4) {
        out = out.replace(v.as_str(), "***");
    }
    out
}

/// `endpoint` resolved against the stream's URL (absolute, `/path` or relative).
pub fn resolve(base: &str, endpoint: &str) -> String {
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        return endpoint.to_owned();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if endpoint.starts_with('/') {
        return format!("{scheme}://{host}{endpoint}");
    }
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    let dir = path.rsplit_once('/').map_or(host, |(d, _)| d);
    format!("{scheme}://{dir}/{endpoint}")
}

struct Out(Mutex<std::io::Stdout>, Vec<String>);

impl Out {
    fn line(&self, text: &str) {
        let one: String = text.lines().collect::<Vec<_>>().join("");
        if let Ok(mut o) = self.0.lock() {
            let _ = writeln!(o, "{one}");
            let _ = o.flush();
        }
    }

    /// A JSON-RPC error for `msg`'s id, so the agent is not left waiting.
    fn fail(&self, msg: &serde_json::Value, why: &str) {
        if let Some(id) = msg.get("id") {
            let why = redact(why, &self.1);
            self.line(&serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": why } }).to_string());
        }
    }
}

/// An HTTP client that follows no redirect. `stream`: for a long-lived event stream (no
/// overall time limit); otherwise each exchange ends within 10 minutes.
fn agent(stream: bool) -> ureq::Agent {
    let b = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(std::time::Duration::from_secs(30)));
    let b = if stream { b } else { b.timeout_global(Some(std::time::Duration::from_secs(600))) };
    b.build().into()
}

/// Run the bridge until stdin closes. `secrets`: the values filled in, taken out of every
/// error text.
pub fn run(url: &str, transport: Transport, headers: &[(String, String)], secrets: &[String]) -> Result<(), String> {
    if !may_carry_secret(url) {
        return Err(format!(
            "the connector's URL is not https (or http to this machine): its secrets are not sent there ({})",
            redact(url, secrets)
        ));
    }
    let out = Arc::new(Out(Mutex::new(std::io::stdout()), secrets.to_vec()));
    let r = match transport {
        Transport::Http => http(url, headers, out),
        Transport::Sse => sse(url, headers, out),
    };
    r.map_err(|e| redact(&e, secrets))
}

fn http(url: &str, headers: &[(String, String)], out: Arc<Out>) -> Result<(), String> {
    let agent = agent(false);
    let session: Arc<Mutex<Option<String>>> = Arc::default();
    let mut workers = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let (agent, session, out, url, headers) = (agent.clone(), session.clone(), out.clone(), url.to_owned(), headers.to_vec());
        let initialize = line.contains("\"initialize\"");
        let work = move || {
            let msg: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            let mut req = agent.post(&url).header("Content-Type", "application/json").header("Accept", "application/json, text/event-stream");
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            if let Some(s) = session.lock().ok().and_then(|s| s.clone()) {
                req = req.header("Mcp-Session-Id", &s);
            }
            let mut resp = match req.send(&line) {
                Ok(r) => r,
                Err(e) => return out.fail(&msg, &format!("cannot reach the connector: {e}")),
            };
            if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                if let Ok(mut g) = session.lock() {
                    *g = Some(s.to_owned());
                }
            }
            let status = resp.status().as_u16();
            if status == 202 || status == 204 {
                return;
            }
            if !(200..300).contains(&status) {
                let body = resp.body_mut().with_config().limit(4096).read_to_string().unwrap_or_default();
                return out.fail(&msg, &format!("the connector answered {status}: {}", body.chars().take(300).collect::<String>()));
            }
            let event_stream = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.starts_with("text/event-stream"));
            let id = msg.get("id").cloned();
            // A notification has no answer to wait for.
            if id.is_none() {
                return;
            }
            if event_stream {
                let reader = resp.into_body().into_reader();
                sse_events(reader, |_, data| {
                    out.line(data);
                    // The stream may stay open: stop at the answer to this message.
                    let v: serde_json::Value = serde_json::from_str(data).unwrap_or_default();
                    !(id.is_some() && v.get("id") == id.as_ref() && (v.get("result").is_some() || v.get("error").is_some()))
                });
            } else {
                match resp.body_mut().with_config().limit(64 << 20).read_to_string() {
                    Ok(b) if !b.trim().is_empty() => out.line(&b),
                    Ok(_) => {}
                    Err(e) => out.fail(&msg, &format!("the connector's answer: {e}")),
                }
            }
        };
        // The session id comes with the answer to initialize: wait for it before going on.
        if initialize {
            work();
        } else {
            workers.push(std::thread::spawn(work));
            workers.retain(|w| !w.is_finished());
        }
    }
    // Answers still on their way get a little time; a connector that hangs does not keep
    // the bridge (and the secrets in its memory) alive.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while workers.iter().any(|w| !w.is_finished()) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if let Some(s) = session.lock().ok().and_then(|s| s.clone()) {
        let mut req = agent.delete(url).header("Mcp-Session-Id", &s);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let _ = req.call();
    }
    Ok(())
}

fn sse(url: &str, headers: &[(String, String)], out: Arc<Out>) -> Result<(), String> {
    let stream_agent = agent(true);
    let agent = agent(false);
    let mut req = stream_agent.get(url).header("Accept", "text/event-stream");
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let resp = req.call().map_err(|e| format!("cannot reach the connector: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("the connector answered {}", resp.status()));
    }
    let endpoint: Arc<(Mutex<Option<String>>, std::sync::Condvar)> = Arc::default();
    {
        let (endpoint, out, base) = (endpoint.clone(), out.clone(), url.to_owned());
        let reader = resp.into_body().into_reader();
        std::thread::spawn(move || {
            sse_events(reader, |event, data| {
                if event == Some("endpoint") {
                    let target = resolve(&base, data.trim());
                    // Only on the configured origin: the headers carry secrets.
                    if origin(&target).is_none() || origin(&target) != origin(&base) {
                        return false;
                    }
                    if let Ok(mut e) = endpoint.0.lock() {
                        *e = Some(target);
                        endpoint.1.notify_all();
                    }
                } else {
                    out.line(data);
                }
                true
            });
            // The stream ended: so does the bridge.
            std::process::exit(0);
        });
    }
    let target = {
        let g = endpoint.0.lock().map_err(|_| "poisoned")?;
        let (g, _) = endpoint.1.wait_timeout_while(g, std::time::Duration::from_secs(30), |e| e.is_none()).map_err(|_| "poisoned")?;
        g.clone().ok_or("the connector named no endpoint on its own origin")?
    };
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
        let mut req = agent.post(&target).header("Content-Type", "application/json");
        for (k, v) in headers {
            req = req.header(k, v);
        }
        match req.send(&line) {
            Ok(r) if r.status().is_success() => {}
            Ok(r) => out.fail(&msg, &format!("the connector answered {}", r.status())),
            Err(e) => out.fail(&msg, &format!("cannot reach the connector: {e}")),
        }
    }
    Ok(())
}
