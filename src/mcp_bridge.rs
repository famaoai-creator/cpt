//! A stdio MCP server that stands between the agent and its connector: how cpt gives a
//! session connectors whose credentials (`{secret:<name>}`) the agent never sees, and the
//! point where connector calls are decided on the data path itself.
//!
//! Every connector of a session runs behind the bridge (`cpt __mcp-bridge <compartment>`):
//! * a remote one (`url`) is forwarded over HTTP; cpt fills the secrets of its URL and
//!   headers in its own memory and sends them only to that origin, so no value is written
//!   to a file the agent reads or put in a program's environment;
//! * a command one is started as the bridge's child (`run_stdio`), its `{secret:}` values
//!   filled in its environment here: the agent talks to the bridge, never to the child.
//!
//! Secrets go only to the configured origin: an SSE endpoint on another scheme, host or
//! port is refused, redirects are not followed (they would carry the headers along), and a
//! secret is not sent over plain `http://` except to this machine. Error texts given back
//! to the agent have every secret value taken out.
//!
//! The bridge is the enforcement point the hook cannot be: it sits on the data path, so a
//! call it refuses never happens, whatever the agent or its hooks do. Before a `tools/call`
//! reaches the connector it is checked against the gate's Cedar policies (the `connect`
//! action of cpt's gate schema), with the call's arguments and what the session did before
//! it (see [`Policy`]); the decision is in the audit log either way.
//!
//! Only cpt starts a bridge, and the bridge has that shown before it fills a secret
//! ([`Caller`]): a launch by its key, cpt's own call by the key of its record. Without a
//! launch's gate it carries only for cpt's own call.
//!
//! Both remote transports: streamable HTTP (`type = "http"`, the default: one POST per
//! message, answered with JSON or an event stream; `Mcp-Session-Id` kept) and the older SSE
//! one (`type = "sse"`: a GET stream that names the endpoint to POST to and carries the
//! replies).

use crate::secrets::{redact, redact_json};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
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
/// A line over [`LINE_LIMIT`] ends the stream with an error, not cut; a stream that cannot
/// be read further ends as it is.
pub fn sse_events(r: impl Read, mut each: impl FnMut(Option<&str>, &str) -> bool) -> Result<(), String> {
    let mut event: Option<String> = None;
    let mut data = String::new();
    let mut r = BufReader::new(r);
    loop {
        let line = match cpt_client::files::read_line_at_most(&mut r, LINE_LIMIT as u64) {
            Ok(Some(line)) => line,
            Err(e) if cpt_client::files::too_large(&e).is_some() => return Err(too_long("the connector")),
            Ok(None) | Err(_) => break,
        };
        let line = line.as_str();
        if line.is_empty() {
            if !data.is_empty() && !each(event.as_deref(), &data) {
                return Ok(());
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
    Ok(())
}

/// The most bytes of one line read from the agent or the connector: the stdio JSON-RPC limit.
const LINE_LIMIT: usize = crate::stdio_rpc::LINE_LIMIT;

/// Why the bridge stopped: `who` wrote a line over [`LINE_LIMIT`].
fn too_long(who: &str) -> String {
    format!("{who} wrote a line over {} MiB, so the bridge stopped (a line is never cut)", LINE_LIMIT >> 20)
}

/// The agent's next line, at most [`LINE_LIMIT`] bytes; `Ok(None)` when it closed its side.
fn agent_line(input: &mut impl BufRead) -> Result<Option<String>, String> {
    cpt_client::files::read_line_at_most(input, LINE_LIMIT as u64).map_err(|e| match cpt_client::files::too_large(&e) {
        Some(_) => too_long("the agent"),
        None => e.to_string(),
    })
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
    let port = if port != 0 {
        port
    } else if scheme == "https" {
        443
    } else if scheme == "http" {
        80
    } else {
        return None;
    };
    Some((scheme, host.to_ascii_lowercase(), port))
}

/// Whether `url` may carry a secret: https, or http to this machine only (the one check,
/// `cpt_adapter::endpoint`).
pub fn may_carry_secret(url: &str) -> bool {
    cpt_adapter::endpoint::may_carry_secret(url)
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
    /// Write one message as a line, the secrets taken out of every text and key of it first
    /// ([`redact_json`]): what the agent reads holds none, however JSON writes it.
    fn message(&self, mut v: Value) {
        if !self.1.is_empty() {
            redact_json(&mut v, &self.1);
        }
        // serde_json writes no line break inside a message: one message, one line.
        if let Ok(mut o) = self.0.lock() {
            let _ = writeln!(o, "{v}");
            let _ = o.flush();
        }
    }

    /// A tool result of one text for `msg`'s id.
    fn answer(&self, msg: &serde_json::Value, text: &str) {
        if let Some(id) = msg.get("id") {
            self.message(serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": text }], "isError": false } }));
        }
    }

    /// A JSON-RPC error for `msg`'s id, so the agent is not left waiting: [`REFUSED`].
    fn fail(&self, msg: &serde_json::Value, why: &str) {
        self.fail_with(msg, REFUSED, why);
    }

    /// A JSON-RPC error of `code` for `msg`'s id.
    fn fail_with(&self, msg: &serde_json::Value, code: i64, why: &str) {
        if let Some(id) = msg.get("id") {
            self.message(serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": why } }));
        }
    }
}

/// The error code of the bridge's own answers: a message cpt refused (the policy) or could
/// not carry out (the connector did not answer). JSON-RPC leaves -32000 to the server. A
/// line that is not one message cpt reads gets JSON-RPC's own code instead
/// ([`cpt_adapter::mcp::Unclassified::code`]).
const REFUSED: i64 = -32000;

/// The one message an agent's line carries, or `None`: a line that is not one JSON object
/// (a batch, not JSON, a key twice, an id that is not an integer) is answered with a
/// JSON-RPC error (-32700 for what is not JSON, -32600 for the rest) and never passed on.
/// Its id is not read, so the error's id is null. Only what this returns is decided and
/// relayed, serialized again: what the connector reads is what was decided.
fn from_agent(out: &Out, line: &str) -> Option<Value> {
    match cpt_adapter::mcp::message(line.as_bytes()) {
        Ok(v) => Some(v),
        Err(why) => {
            out.fail_with(&json!({ "id": null }), why.code(), &format!("cpt refused the message: {why}"));
            None
        }
    }
}

/// The one message a connector's line carries, and its text serialized again; `None` (said
/// on stderr, not passed on) for a line that is not one JSON object. So the agent reads only
/// what the bridge read: an answer the bridge cannot see (in a batch, say) would reach the
/// agent while its outcome went unrecorded.
fn from_connector(data: &str) -> Option<(Value, String)> {
    match cpt_adapter::mcp::message(data.as_bytes()) {
        Ok(v) => {
            let text = v.to_string();
            Some((v, text))
        }
        Err(why) => {
            crate::diag::warn("bridge.message", format!("the connector wrote what is not one JSON-RPC message ({why}); it is not passed on"));
            None
        }
    }
}

/// Whether `msg` is the agent's `initialize`, read from the message and not its text: a call
/// whose arguments say "initialize" is not one, and does not hold up the lines after it.
fn initializes(msg: &Value) -> bool {
    msg.get("method").and_then(Value::as_str) == Some("initialize")
}

/// An HTTP client that follows no redirect. `stream`: for a long-lived event stream (no
/// overall time limit); otherwise each exchange ends within 10 minutes.
fn agent(stream: bool) -> ureq::Agent {
    let b = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_connect(Some(std::time::Duration::from_secs(30)));
    let b = if stream { b } else { b.timeout_global(Some(std::time::Duration::from_secs(600))) };
    b.build().into()
}

/// Run the bridge until stdin closes. `secrets`: the values filled in, taken out of every
/// error text. `own_call`: the caller is cpt itself (`cpt __mcp-bridge <c> --own-call`, see
/// [`no_answer`]).
pub fn run(url: &str, transport: Transport, headers: &[(String, String)], secrets: &[String], policy: Arc<Policy>, own_call: bool) -> Result<(), String> {
    if !may_carry_secret(url) {
        return Err(format!(
            "the connector's URL is not https (or http to this machine: localhost, 127.0.0.1 or [::1]): its secrets are not sent there ({})",
            redact(url, secrets)
        ));
    }
    let out = Arc::new(Out(Mutex::new(std::io::stdout()), secrets.to_vec()));
    let r = match transport {
        Transport::Http => http(url, headers, out, policy.clone(), own_call),
        Transport::Sse => sse(url, headers, out, policy.clone(), own_call),
    };
    // However the transport ended: no answer is read after this.
    policy.ended();
    r.map_err(|e| redact(&e, secrets))
}

/// Whether a message from the connector answers a request (its result, or an error).
fn answers(v: &Value) -> bool {
    v.get("result").is_some() || v.get("error").is_some()
}

/// No answer of the connector to `msg` can come any more: whoever waits for one is told now.
/// A session gets an error. cpt's own call (`own_call`) gets the bridge's end, which it reads
/// as no answer (outcome unknown): the connector's lines are passed on as they are, so its
/// words can say anything an error says, but they cannot close the bridge's output.
/// Only a request waits for an answer: a notification has no id, and a response (the
/// session's reply to the connector's own request, which has an id from the connector's
/// count) has no method and is taken with 202 and nothing more.
fn no_answer(out: &Out, policy: &Policy, own_call: bool, msg: &Value, why: &str) {
    if msg.get("id").is_none() || msg.get("method").is_none() {
        return;
    }
    if own_call {
        policy.ended();
        eprintln!("cpt: {}", redact(why, &out.1));
        std::process::exit(1);
    }
    out.fail(msg, why);
}

fn http(url: &str, headers: &[(String, String)], out: Arc<Out>, policy: Arc<Policy>, own_call: bool) -> Result<(), String> {
    let agent = agent(false);
    let session: Arc<Mutex<Option<String>>> = Arc::default();
    let mut workers: Vec<std::thread::JoinHandle<()>> = Vec::new();
    let mut input = std::io::stdin().lock();
    // The agent's side ends when it closes, or with why it could not be read: either way the
    // calls on their way end as below.
    let stopped = loop {
        let line = match agent_line(&mut input) {
            Ok(Some(line)) => line,
            Ok(None) => break Ok(()),
            Err(why) => break Err(why),
        };
        if line.trim().is_empty() {
            continue;
        }
        let Some(msg) = from_agent(&out, &line) else { continue };
        let line = msg.to_string();
        let (agent, session, out, url, headers, policy) = (agent.clone(), session.clone(), out.clone(), url.to_owned(), headers.to_vec(), policy.clone());
        let initialize = initializes(&msg);
        let work = move || {
            let id = msg.get("id").cloned();
            let tool = msg["params"]["name"].as_str().unwrap_or_default().to_owned();
            let args = cpt_adapter::mcp::tool_call(&msg).map(|(_, args)| args);
            let is_call = args.is_some();
            if let Some(args) = args {
                match policy.decide(id.as_ref(), &tool, &args) {
                    Verdict::Pass => {}
                    Verdict::Refuse(why) => return out.fail(&msg, &why),
                    Verdict::Answer(text) => return out.answer(&msg, &text),
                }
            }
            // Every way on from here without an answer says so, and ends the wait for it: the
            // exchange is the only place its answer could come from. `why` is recorded, `told`
            // is said to whoever waits.
            let unanswered = |why: &str, told: &str| {
                if is_call {
                    policy.unanswered(id.as_ref(), &tool, why);
                }
                no_answer(&out, &policy, own_call, &msg, told);
            };
            let mut req = agent.post(&url).header("Content-Type", "application/json").header("Accept", "application/json, text/event-stream");
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            if let Some(s) = session.lock().ok().and_then(|s| s.clone()) {
                req = req.header("Mcp-Session-Id", &s);
            }
            let mut resp = match req.send(&line) {
                Ok(r) => r,
                // It may have been sent before the connection failed.
                Err(e) => return unanswered("cannot reach the connector", &format!("cannot reach the connector: {e}")),
            };
            if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                if let Ok(mut g) = session.lock() {
                    *g = Some(s.to_owned());
                }
            }
            let status = resp.status().as_u16();
            if status == 202 || status == 204 {
                return unanswered("the connector gave no answer", "the connector gave no answer");
            }
            if !(200..300).contains(&status) {
                let body = crate::webread::body_text(resp.body_mut(), 4096).unwrap_or_default();
                let told = format!("the connector answered {status}: {}", body.chars().take(300).collect::<String>());
                return unanswered(&format!("the connector answered {status}"), &told);
            }
            let event_stream = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.starts_with("text/event-stream"));
            // A notification has no answer to wait for.
            if id.is_none() {
                return unanswered("the call asked for no answer", "");
            }
            if event_stream {
                let reader = resp.into_body().into_reader();
                let mut answered = false;
                let read = sse_events(reader, |_, data| {
                    let Some((v, data)) = from_connector(data) else { return true };
                    answered = v.get("id") == id.as_ref() && answers(&v);
                    if answered && is_call {
                        policy.outcome(id.as_ref(), &tool, data.as_bytes());
                    }
                    out.message(v);
                    // The stream may stay open: stop at the answer to this message.
                    !answered
                });
                if !answered {
                    let why = read.err().unwrap_or_else(|| "the connector's stream ended before its answer".into());
                    unanswered(&why, &why);
                }
            } else {
                match crate::webread::body_text(resp.body_mut(), 64 << 20) {
                    Ok(b) if !b.trim().is_empty() => {
                        let read = from_connector(&b);
                        let answer = read.as_ref().is_some_and(|(v, _)| answers(v));
                        if let Some((v, b)) = read {
                            if answer && is_call {
                                policy.outcome(id.as_ref(), &tool, b.as_bytes());
                            }
                            out.message(v);
                        }
                        if !answer {
                            let why = "the connector's answer cannot be read";
                            unanswered(why, why);
                        }
                    }
                    Ok(_) => unanswered("the connector gave no answer", "the connector gave no answer"),
                    Err(e) => unanswered("the connector's answer cannot be read", &format!("the connector's answer: {e}")),
                }
            }
        };
        // The session id comes with the answer to initialize: wait for it before going on.
        if initialize {
            work();
        } else {
            workers.retain(|w| !w.is_finished());
            if workers.len() >= 64 {
                if let Some(first) = workers.drain(..1).next() {
                    let _ = first.join();
                }
            }
            workers.push(std::thread::spawn(work));
        }
    };
    // Answers still on their way get a little time; a connector that hangs does not keep
    // the bridge (and the secrets in its memory) alive.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while workers.iter().any(|w| !w.is_finished()) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // Before the goodbye below, which a connector that hangs can hold up for minutes.
    policy.ended();
    if let Some(s) = session.lock().ok().and_then(|s| s.clone()) {
        let mut req = agent.delete(url).header("Mcp-Session-Id", &s);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let _ = req.call();
    }
    stopped
}

/// How long the legacy event stream may say nothing at all (no event, no keep-alive) while
/// a request waits for its answer on it, before the request is given up: as long as one
/// exchange over HTTP may take. The stream itself has no time limit: it is idle rightly
/// while nothing is asked.
const SSE_IDLE: std::time::Duration = std::time::Duration::from_secs(600);

/// The requests sent over the legacy transport whose answers are to come on the stream.
#[derive(Default)]
struct Waiting {
    /// By id: the tool of a `tools/call` (`None` for any other request), and when it was sent.
    sent: std::collections::HashMap<Value, (Option<String>, std::time::Instant)>,
    /// Ids given up ([`SSE_IDLE`]), so an answer that comes after all is not passed on as a
    /// second answer. At most [`Waiting::LATE`] are kept.
    late: std::collections::HashSet<Value>,
}

impl Waiting {
    const LATE: usize = 1024;

    /// Take out the requests for which the stream has said nothing for `limit`: neither
    /// since they were sent nor since it was last `heard`.
    fn overdue(&mut self, heard: std::time::Instant, now: std::time::Instant, limit: std::time::Duration) -> Vec<(Value, Option<String>)> {
        let ids: Vec<Value> =
            self.sent.iter().filter(|(_, (_, sent))| now.saturating_duration_since(heard.max(*sent)) >= limit).map(|(id, _)| id.clone()).collect();
        ids.into_iter()
            .filter_map(|id| {
                let (tool, _) = self.sent.remove(&id)?;
                if self.late.len() < Self::LATE {
                    self.late.insert(id.clone());
                }
                Some((id, tool))
            })
            .collect()
    }
}

/// A reader that notes when it last read anything (an event, or a keep-alive comment).
struct Heard<R>(R, Arc<Mutex<std::time::Instant>>);

impl<R: Read> Read for Heard<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        if let (true, Ok(mut at)) = (n > 0, self.1.lock()) {
            *at = std::time::Instant::now();
        }
        Ok(n)
    }
}

fn sse(url: &str, headers: &[(String, String)], out: Arc<Out>, policy: Arc<Policy>, own_call: bool) -> Result<(), String> {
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
    // The requests sent, by id: their answers come on the stream, not with the POST.
    let pending: Arc<Mutex<Waiting>> = Arc::default();
    let heard = Arc::new(Mutex::new(std::time::Instant::now()));
    {
        // A connector that went away without closing the stream: a request is not left
        // waiting for as long as the agent would wait. Its write, if it is one, is recorded
        // as unanswered (it may have happened), and whoever waits is told.
        let (out, pending, policy, heard) = (out.clone(), pending.clone(), policy.clone(), heard.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let Ok(heard) = heard.lock().map(|at| *at) else { return };
            let Ok(overdue) = pending.lock().map(|mut p| p.overdue(heard, std::time::Instant::now(), SSE_IDLE)) else { return };
            for (id, tool) in overdue {
                let why = format!("the connector sent nothing for {} minutes", SSE_IDLE.as_secs() / 60);
                if let Some(tool) = &tool {
                    policy.unanswered(Some(&id), tool, &why);
                }
                no_answer(&out, &policy, own_call, &serde_json::json!({ "id": id, "method": "" }), &why);
            }
        });
    }
    {
        let (endpoint, out, base, pending, policy) = (endpoint.clone(), out.clone(), url.to_owned(), pending.clone(), policy.clone());
        let reader = Heard(resp.into_body().into_reader(), heard);
        std::thread::spawn(move || {
            let read = sse_events(reader, |event, data| {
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
                } else if let Some((v, data)) = from_connector(data) {
                    // The connector's own requests have ids too: only an answer takes the call.
                    if let Some(id) = v.get("id").filter(|_| answers(&v)) {
                        let (sent, late) = pending.lock().map(|mut p| (p.sent.remove(id), p.late.remove(id))).unwrap_or_default();
                        if late {
                            // Whoever waited was told it failed, and its write is recorded
                            // as unanswered: a second answer is not passed on.
                            crate::diag::warn("bridge.late-answer", "the connector answered a request after it was given up; the answer is not passed on");
                            return true;
                        }
                        if let Some((Some(tool), _)) = sent {
                            policy.outcome(Some(id), &tool, data.as_bytes());
                        }
                    }
                    out.message(v);
                }
                true
            });
            // The stream ended: so does the bridge, once the writes no answer can come for
            // any more are recorded.
            policy.ended();
            if let Err(why) = read {
                eprintln!("cpt: {why}");
                std::process::exit(1);
            }
            std::process::exit(0);
        });
    }
    let target = {
        let g = endpoint.0.lock().map_err(|_| "poisoned")?;
        let (g, _) = endpoint.1.wait_timeout_while(g, std::time::Duration::from_secs(30), |e| e.is_none()).map_err(|_| "poisoned")?;
        g.clone().ok_or("the connector named no endpoint on its own origin")?
    };
    let mut input = std::io::stdin().lock();
    let stopped = loop {
        let line = match agent_line(&mut input) {
            Ok(Some(line)) => line,
            Ok(None) => break Ok(()),
            Err(why) => break Err(why),
        };
        if line.trim().is_empty() {
            continue;
        }
        let Some(msg) = from_agent(&out, &line) else { continue };
        let line = msg.to_string();
        let tool = msg["params"]["name"].as_str().unwrap_or_default().to_owned();
        let args = cpt_adapter::mcp::tool_call(&msg).map(|(_, args)| args);
        let is_call = args.is_some();
        if let Some(args) = args {
            match policy.decide(msg.get("id"), &tool, &args) {
                Verdict::Pass => {}
                Verdict::Refuse(why) => {
                    out.fail(&msg, &why);
                    continue;
                }
                Verdict::Answer(text) => {
                    out.answer(&msg, &text);
                    continue;
                }
            }
        }
        // What waits for an answer on the stream (a request: see `no_answer`).
        if let (Some(id), true, Ok(mut p)) = (msg.get("id"), msg.get("method").is_some(), pending.lock()) {
            p.sent.insert(id.clone(), (is_call.then(|| tool.clone()), std::time::Instant::now()));
        }
        // Whoever waits is told a call failed, so its write ends here too. If its answer came
        // on the stream first, that is how it ended.
        let unanswered = |why: &str, told: &str| {
            // Told now, and not once more when the stream stays silent; not at all when
            // it was given up meanwhile (whoever takes it from the waiting tells).
            if let (Some(id), true) = (msg.get("id"), msg.get("method").is_some()) {
                if !pending.lock().is_ok_and(|mut p| p.sent.remove(id).is_some()) {
                    return;
                }
            }
            if is_call {
                policy.unanswered(msg.get("id"), &tool, why);
            }
            no_answer(&out, &policy, own_call, &msg, told);
        };
        let mut req = agent.post(&target).header("Content-Type", "application/json");
        for (k, v) in headers {
            req = req.header(k, v);
        }
        match req.send(&line) {
            Ok(r) if r.status().is_success() => {
                if msg.get("id").is_none() {
                    unanswered("the call asked for no answer", "");
                }
            }
            Ok(r) => {
                let why = format!("the connector answered {}", r.status());
                unanswered(&why, &why);
            }
            Err(e) => unanswered("cannot reach the connector", &format!("cannot reach the connector: {e}")),
        }
    };
    // As over HTTP: the answers to writes get a little time to come.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while policy.awaits() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    stopped
}

// ---------------------------------------------------------------------------
// The bridge's own gate: connector calls decided on the data path, where they
// pass in plain, with the arguments and what the session did before them.
// ---------------------------------------------------------------------------

/// What a `tools/call` is checked against: the gate's Cedar policies of the launch (the
/// `connect` action), with the temporal context counted from the audit log. The bridge
/// scans the log incrementally (only lines appended since its last check), so the cost of
/// a call does not grow with the history.
pub struct Policy {
    mode: Mode,
    /// The connection this bridge serves (its name in connections.toml).
    connection: String,
    state: std::sync::Mutex<Scan>,
    inline: std::sync::Mutex<Inline>,
    /// A connector cpt started with `hosts` (`CPT_MCP_HOSTS`): the hosts its calls may name.
    /// See [`url_refusal`].
    reach: Option<Vec<String>>,
}

/// The writes a bridge lets through itself.
#[derive(Default)]
struct Inline {
    /// Those whose answers are awaited: (the call's JSON-RPC id, else its tool; action id),
    /// oldest first.
    awaited: Vec<(String, String)>,
    /// The connector ended ([`Policy::ended`]): nobody would record how another write ended.
    over: bool,
}

/// URL schemes that never go through cpt's door: a local file, the browser's own pages,
/// code. A connector given `hosts` (a browser) is never told to open one.
const LOCAL_SCHEMES: &[&str] = &[
    "file",
    "chrome",
    "chrome-extension",
    "chrome-untrusted",
    "chrome-search",
    "edge",
    "brave",
    "opera",
    "vivaldi",
    "about",
    "view-source",
    "devtools",
    "javascript",
    "data",
    "blob",
    "filesystem",
    "ftp",
    "smb",
    "resource",
    "moz-extension",
];

/// Why a call of a connector that may reach only `hosts` is refused, by its arguments:
/// a text that is a URL of a local scheme (`file:`, `chrome:`, `view-source:`, `data:` ...;
/// `about:blank` aside), anything holding `file:/`, or an `http(s)`/`ws(s)` URL of another
/// host. The door refuses other hosts anyway (and records it); this refuses what never
/// reaches the door, and says so before the connector acts. Text that only mentions a URL
/// among other words is not looked at.
pub fn url_refusal(hosts: &[String], args: &Value) -> Option<String> {
    match args {
        Value::String(s) => string_refusal(hosts, s),
        Value::Array(a) => a.iter().find_map(|x| url_refusal(hosts, x)),
        Value::Object(m) => m.iter().find_map(|(k, x)| string_refusal(hosts, k).or_else(|| url_refusal(hosts, x))),
        _ => None,
    }
}

/// One string: read as a browser reads a URL (tabs and line breaks dropped, `\` as `/`),
/// then every web URL in it, wherever it stands, must be to one of the hosts.
fn string_refusal(hosts: &[String], s: &str) -> Option<String> {
    let norm: String = s.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect::<String>().replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if lower.contains("file:/") {
        return Some("a file URL: this connector reaches only its hosts, never this machine's files".into());
    }
    let t = lower.trim_matches(|c: char| c.is_control() || c == ' ');
    if let Some((scheme, rest)) = t.split_once(':') {
        let named = !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
        if named && !rest.trim_start().is_empty() && LOCAL_SCHEMES.contains(&scheme) && t != "about:blank" {
            return Some(format!("a {scheme}: URL: this connector reaches only its hosts"));
        }
    }
    // A string that is a URL (prose that mentions one is not opened: typing it is not going
    // there), with a web scheme or none (`//host`, which a browser completes).
    let after = ["https://", "http://", "wss://", "ws://", "//"].iter().find_map(|p| t.strip_prefix(p));
    if let Some(after) = after {
        let authority = after.split(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace()).next().unwrap_or_default();
        let hostport = authority.rsplit('@').next().unwrap_or_default();
        let host =
            if let Some(v6) = hostport.strip_prefix('[') { v6.split(']').next().unwrap_or_default() } else { hostport.split(':').next().unwrap_or_default() };
        if host.is_empty() || !crate::egress::allowed(hosts, host) {
            return Some(format!("{host:?} is not among this connector's hosts ({})", hosts.join(", ")));
        }
    } else if let Some((scheme, _)) = t.split_once("://") {
        if ["http", "https", "ws", "wss"].contains(&scheme) {
            return Some(format!("{t:?} is no URL this connector can open"));
        }
    }
    None
}

/// What the bridge does with a `tools/call`.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Forward it to the connector.
    Pass,
    /// Answer with an error.
    Refuse(String),
    /// Answer with this text as the tool's result (a write deferred for a decision).
    Answer(String),
}

/// Who started the bridge, once it has shown it: only cpt starts one, and a compartment's
/// secrets are filled in for nobody else. Naming the compartment (`CPT_SESSION`) shows
/// nothing: any program can set a variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// A launch of the compartment (`cpt run` wrote the bridge into the agent's MCP
    /// configuration, with the launch's key): every call is decided by the launch's gate.
    Launch { root: PathBuf, run: String },
    /// cpt itself, for a call it decided already (`cpt act`), outside any launch.
    Cpt,
}

impl Caller {
    /// The caller the bridge's environment shows, for `connection` of `compartment`.
    /// A launch is named by `CPT_RUN` and `CPT_ROOT` and shown by its key
    /// ([`crate::life::Launch::shown_for`]), and the connector is one its record holds, as
    /// cpt wrote it ([`crate::life::Launch::runs_connector`]); cpt's own call by [`crate::life::OWN_CALL_ENV`]
    /// and the key of its record ([`crate::life::own_call_shown`]). Anything else is
    /// refused, and told how a bridge is started.
    pub fn shown(compartment: &str, connection: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<Caller, String> {
        let set = |k: &str| env(k).filter(|v| !v.is_empty());
        if set("CPT_SESSION").as_deref() != Some(compartment) {
            return Err(format!("the secrets of '{compartment}' are for a connector of its own session"));
        }
        let key = set(crate::life::KEY_ENV);
        let root = set(crate::hook::ROOT_ENV).map(PathBuf::from);
        match (set("CPT_RUN"), set(crate::life::OWN_CALL_ENV), root) {
            (Some(run), _, Some(root)) => {
                let launch = crate::life::launch(&root, &run)?.ok_or_else(|| format!("the launch {run} is not in the audit log of {}; refused", root.display()))?;
                launch.shown_for(key.as_deref(), compartment)?;
                launch.runs_connector(connection, &crate::connect::bridged_sha256(env))?;
                Ok(Caller::Launch { root, run })
            }
            (None, Some(from), Some(root)) => {
                crate::life::own_call_shown(&root, &from, key.as_deref(), compartment, connection)?;
                Ok(Caller::Cpt)
            }
            _ => Err(format!(
                "a connector's bridge is started by cpt only: by the session cpt run starts (its MCP configuration names the launch: CPT_RUN, CPT_ROOT and {}), or by cpt act.                  This one names neither, so no secret of '{compartment}' is given to it. An MCP configuration written by hand or kept from an earlier session does not work: start the session with cpt run",
                crate::life::KEY_ENV
            )),
        }
    }
}

enum Mode {
    Enforce(Box<Enforce>),
    /// cpt's own call, shown to be one ([`Caller::Cpt`]): the decision was made before the
    /// bridge was started, so it passes calls through.
    Permissive,
    /// A launch was named but cannot be enforced: every call is refused with this reason.
    Broken(String),
}

struct Enforce {
    root: PathBuf,
    run: String,
    /// The matter the launch works for, if its work was opened by one.
    matter: Option<String>,
    compartment: String,
    llm: String,
    cedar: Result<crate::cedar::Forbids, String>,
    /// The patterns of this connection's tools that only read (from the launch's record).
    reads: Vec<String>,
    /// When the launch started (unix), for `session_minutes`.
    started: Option<i64>,
}

#[derive(Default)]
struct Scan {
    /// `seq` of the first line of the segment being read (`None`: not known yet).
    first: Option<u64>,
    /// Bytes of that segment read so far.
    offset: u64,
    session_calls: u64,
    /// Per (connection, tool): allowed calls of this session, and of today (UTC) of the
    /// compartment, as far as the open segment reaches back.
    prior: std::collections::BTreeMap<(String, String), u64>,
    day: std::collections::BTreeMap<(String, String), u64>,
    events: std::collections::BTreeSet<String>,
}

impl Policy {
    /// The policy of the bridge of `connection` for the caller it was shown to have: a
    /// launch's gate (anything of it that cannot be enforced refuses every call), or none
    /// for cpt's own call. `env`: the bridge's environment, for the connector's hosts.
    pub fn load(connection: &str, caller: &Caller, env: &dyn Fn(&str) -> Option<String>) -> Policy {
        let reach = env("CPT_MCP_HOSTS").map(|h| serde_json::from_str::<Vec<String>>(&h).unwrap_or_default());
        let mode = match caller {
            Caller::Cpt => Mode::Permissive,
            Caller::Launch { root, run } => match Self::enforce(root, run, connection) {
                Ok(e) => Mode::Enforce(Box::new(e)),
                Err(e) => Mode::Broken(e),
            },
        };
        Policy { mode, connection: connection.into(), state: Default::default(), inline: Default::default(), reach }
    }

    fn enforce(root: &Path, run: &str, connection: &str) -> Result<Enforce, String> {
        let launch = crate::life::launch(root, run)?.ok_or_else(|| format!("the launch {run} is not in the audit log"))?;
        let gate: Option<crate::gate::Gate> = match launch.start.get("gate") {
            None | Some(Value::Null) => None,
            Some(g) => Some(serde_json::from_value(g.clone()).map_err(|e| format!("the launch's gate cannot be read: {e}"))?),
        };
        let cedar = match gate.and_then(|g| g.cedar) {
            Some(text) => crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, &text, "gate.cedar"),
            None => crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, "", "gate.cedar"),
        };
        let reads: Vec<String> = [connection, connection.split(':').next().unwrap_or(connection)]
            .iter()
            .flat_map(|n| launch.start["reads"][*n].as_array().cloned().unwrap_or_default())
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect();
        let started = launch.start["time"].as_str().and_then(crate::clock::parse).or(Some(crate::clock::now_unix()));
        let matter = crate::matter::of_launch(root, &launch.start).map(|(_, m)| m);
        Ok(Enforce {
            root: root.to_path_buf(),
            run: run.into(),
            matter,
            compartment: launch.start["compartment"].as_str().unwrap_or_default().into(),
            llm: launch.start["llm"].as_str().unwrap_or_default().into(),
            cedar,
            reads,
            started,
        })
    }

    /// Take in the lines appended to the open segment since the last check. Only bridge
    /// events of this run count towards the session; the day's count is the compartment's.
    fn scan(&self, e: &Enforce) -> Result<(), String> {
        let path = crate::audit::log_path(&e.root);
        let mut scan = self.state.lock().map_err(|_| "poisoned")?;
        let f = std::fs::File::open(&path).map_err(|err| format!("cannot read the audit log: {err}"))?;
        let len = f.metadata().map_err(|err| format!("cannot read the audit log: {err}"))?.len();
        // From the file opened, not the name: a seal may put a new file there meanwhile.
        let first = {
            use std::io::{BufRead, Seek, SeekFrom};
            let mut head = f.try_clone().map_err(cpt_client::files::failed("read", &path))?;
            head.seek(SeekFrom::Start(0)).map_err(cpt_client::files::failed("read", &path))?;
            let mut line = String::new();
            std::io::BufReader::new(head).read_line(&mut line).map_err(cpt_client::files::failed("read", &path))?;
            serde_json::from_str::<Value>(line.trim_end()).ok().and_then(|v| v["seq"].as_u64())
        };
        // The segment being counted was sealed: what it got since the last scan is read from
        // its sealed file first, then the new segment from its start (docs/formal/audit A2).
        if let Some(was) = scan.first.filter(|was| first != Some(*was)) {
            let seals = crate::audit::seals(&e.root)?;
            let sealed = crate::audit::segment_file(&e.root, &seals, was)
                .filter(|p| *p != path)
                .ok_or("the audit log segment the gate was counting was sealed and cannot be found")?;
            let old = std::fs::File::open(&sealed).map_err(|err| format!("cannot read {}: {err}", sealed.display()))?;
            let from = scan.offset;
            Self::count(&mut scan, e, old, from)?;
            scan.offset = 0;
            scan.first = None;
        }
        if scan.first.is_none() {
            scan.first = first;
        }
        if len == scan.offset {
            return Ok(());
        }
        let from = scan.offset;
        scan.offset = Self::count(&mut scan, e, f, from)?;
        Ok(())
    }

    /// Count the allowed connector calls in the whole lines of `f` from byte `from`; where
    /// the lines read end.
    fn count(scan: &mut Scan, e: &Enforce, f: std::fs::File, from: u64) -> Result<u64, String> {
        use std::io::{BufRead, Seek, SeekFrom};
        let mut f = f;
        f.seek(SeekFrom::Start(from)).map_err(|err| err.to_string())?;
        let mut reader = std::io::BufReader::new(f);
        let mut line = String::new();
        let mut pos = from;
        let today = crate::clock::date(crate::clock::now_unix());
        loop {
            line.clear();
            let n = reader.read_line(&mut line).map_err(|err| err.to_string())?;
            if n == 0 {
                break;
            }
            if !line.ends_with('\n') {
                break; // a line still being written: the next scan takes it
            }
            pos += n as u64;
            let trimmed = line.trim_end();
            // Most lines are not connector calls: match cheaply before parsing.
            if trimmed.contains("\"access\":\"bridge\"") || trimmed.contains(r#""access":"bridge""#) {
                if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                    if v["access"] == "bridge" && v["allowed"] == true {
                        let connection = v["connection"].as_str().unwrap_or_default();
                        let tool = v["ctool"].as_str().unwrap_or_default();
                        if v["run"].as_str() == Some(e.run.as_str()) {
                            scan.session_calls += 1;
                            *scan.prior.entry((connection.into(), tool.into())).or_insert(0) += 1;
                            scan.events.insert(format!("{connection}:{tool}"));
                        }
                        let is_today = v["time"].as_str().and_then(crate::clock::parse).is_some_and(|t| crate::clock::date(t) == today);
                        if is_today && v["compartment"].as_str() == Some(e.compartment.as_str()) {
                            *scan.day.entry((connection.into(), tool.into())).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        Ok(pos)
    }

    /// Decide a `tools/call`: `None` allows, `Some(reason)` refuses. Every decision is in
    /// the audit log; when the log cannot be written the call is refused.
    pub fn check(&self, tool: &str, args: &Value) -> Option<String> {
        let Mode::Enforce(e) = &self.mode else {
            return match &self.mode {
                Mode::Broken(why) => Some(format!("the connector's gate cannot be enforced, so the call is refused: {why}")),
                _ => None,
            };
        };
        if let Err(why) = crate::policy::check_session_destinations(&e.root, &e.run, &[&self.connection]) {
            self.record_refusal(tool, &why);
            return Some(why);
        }
        if let Err(err) = self.scan(e) {
            return Some(format!("the audit log cannot be scanned, so the call is refused: {err}"));
        }
        let (session_calls, prior_same, day_same, events) = {
            let scan = self.state.lock().map(|s| {
                (
                    s.session_calls,
                    s.prior.get(&(self.connection.clone(), tool.to_owned())).copied().unwrap_or(0),
                    s.day.get(&(self.connection.clone(), tool.to_owned())).copied().unwrap_or(0),
                    s.events.iter().cloned().collect::<Vec<_>>(),
                )
            });
            match scan {
                Ok(x) => x,
                Err(_) => return Some("the connector's gate state is broken".into()),
            }
        };
        let minutes = e.started.map(|t| (crate::clock::now_unix() - t).div_euclid(60)).unwrap_or(0);
        let read_only = crate::connect::reads_tool(&e.reads, tool);
        let ctx = json!({
            "run": e.run, "llm": e.llm, "connection": self.connection, "tool": tool,
            "args_json": args.to_string(), "read_only": read_only,
            "session_minutes": minutes, "session_calls": session_calls,
            "prior_same": prior_same, "day_same": day_same, "session_events": events,
        });
        let refused = match &e.cedar {
            Err(err) => Some((format!("the gate policy does not parse, so the call is refused: {err}"), Vec::new())),
            Ok(f) => match f.check(("Cpt::Compartment", &e.compartment), "connect", ("Cpt::Compartment", &e.compartment), ctx) {
                Ok(None) => None,
                Ok(Some(x)) => Some((format!("the operator's gate policy refused: {}", x.reason), x.by)),
                Err(err) => Some((format!("the operator's gate policy could not decide, so the call is refused: {err}"), Vec::new())),
            },
        };
        let event = json!({
            "tool": "mcp-bridge", "access": "bridge", "connection": self.connection, "ctool": tool,
            "allowed": refused.is_none(), "run": e.run, "session": e.compartment, "compartment": e.compartment,
            "input_sha256": crate::audit::sha256_hex(args.to_string().as_bytes()),
            "reason": refused.as_ref().map(|(r, _)| r.clone()), "policy": refused.as_ref().map(|(_, by)| by.clone()),
        });
        match crate::audit::append(&e.root, &event) {
            Ok(_) => refused.map(|(r, _)| r),
            Err(err) => Some(refused.map(|(r, _)| r).unwrap_or_else(|| format!("audit log unavailable, so the call is refused: {err}"))),
        }
    }

    /// Record a call refused before the gate (it names a place the connector may not reach).
    fn record_refusal(&self, tool: &str, why: &str) {
        if let Mode::Enforce(e) = &self.mode {
            let _ = crate::audit::append(
                &e.root,
                &json!({
                    "tool": "mcp-bridge", "access": "bridge", "connection": self.connection, "ctool": tool,
                    "allowed": false, "run": e.run, "session": e.compartment, "compartment": e.compartment, "reason": why,
                }),
            );
        }
    }

    /// Decide a `tools/call` in full: the operator's gate first; then, for a tool that is
    /// not among the connection's reads, cpt's decision on writes (see [`crate::act`]):
    /// inline (forwarded), deferred (answered with where it waits) or refused.
    pub fn decide(&self, call: Option<&Value>, tool: &str, args: &Value) -> Verdict {
        if let Some(why) = self.reach.as_ref().and_then(|h| url_refusal(h, args)) {
            self.record_refusal(tool, &why);
            return Verdict::Refuse(why);
        }
        if let Some(why) = self.check(tool, args) {
            return Verdict::Refuse(why);
        }
        let Mode::Enforce(e) = &self.mode else { return Verdict::Pass };
        if crate::connect::reads_tool(&e.reads, tool) {
            return Verdict::Pass;
        }
        match self.write(e, call, tool, args) {
            Ok(v) => v,
            Err(err) => Verdict::Refuse(format!("cpt could not decide this write, so it is refused: {err}")),
        }
    }

    fn write(&self, e: &Enforce, call: Option<&Value>, tool: &str, args: &Value) -> Result<Verdict, String> {
        // Held until the write is among the awaited ones: `ended`, on the thread that reads
        // the connector, comes before the decision (nothing is made) or finds the write.
        let mut inline = self.inline.lock().map_err(|_| "the bridge's record of its writes is broken")?;
        if inline.over {
            return Ok(Verdict::Refuse("the connector ended, so the call is not made".into()));
        }
        let config = cpt_client::env::config_dir().ok_or("no config folder")?;
        let state = cpt_client::env::state_dir().ok_or("no state folder")?;
        let conns = crate::connect::Connections::load(&config)?;
        let Some(effect) = conns.effects.get(&self.connection).and_then(|t| crate::act::effect_of(t, tool)) else {
            return Ok(Verdict::Refuse(format!(
                "'{tool}' of '{}' is neither among the tools that only read nor among its declared effects, so the call is refused: \
                 the operator declares what it does in connections.toml (effects = {{ \"{tool}\" = \"reversible\" | \"irreversible\" }})",
                self.connection
            )));
        };
        let c = crate::label::CompartmentId::new(&e.compartment)?;
        let origin = crate::origin::of_session(&e.root, &e.run)?;
        let v = crate::act::request(crate::act::Request {
            root: &e.root,
            config: &config,
            state: &state,
            compartment: &c,
            run: Some(&e.run),
            connection: &self.connection,
            tool,
            args,
            effect,
            matter: e.matter.as_deref(),
            derived_from: origin,
            by: &crate::work::actor(false, Some(&e.run)),
            ext: None,
            now: crate::clock::now_unix(),
        })?;
        Ok(match v {
            crate::act::Verdict::Inline { act, .. } => {
                inline.awaited.push((call_key(call, tool), act));
                Verdict::Pass
            }
            crate::act::Verdict::Deferred { act, why } => Verdict::Answer(format!(
                "Not done yet: cpt keeps this write as action {}/{act} ({why}). It is made when the person or a rule of the person's policy decides \
                 (cpt act deliver); do not ask again. Its result will show in the matter or in `cpt act list`.",
                e.compartment
            )),
            crate::act::Verdict::Refused(why) => Verdict::Refuse(format!("cpt refuses this write: {why}")),
        })
    }

    /// Record what a call came back with (`call`: its JSON-RPC id, which pairs the answer
    /// with the write it answers when calls of one tool run side by side). `None` in permissive mode (nothing is enforced,
    /// so nothing is the bridge's to say).
    pub fn outcome(&self, call: Option<&Value>, tool: &str, response: &[u8]) {
        let Mode::Enforce(e) = &self.mode else { return };
        self.finish(e, call, tool, &serde_json::from_slice(response).map_err(|x| x.to_string()));
        let event = json!({
            "tool": "mcp-bridge", "access": "bridge-outcome", "connection": self.connection, "ctool": tool,
            "run": e.run, "session": e.compartment, "compartment": e.compartment,
            "response_sha256": crate::audit::sha256_hex(response), "response_bytes": response.len(),
        });
        // An outcome that cannot be recorded is no reason to refuse what already happened.
        let _ = crate::audit::append(&e.root, &event);
    }

    /// A call to which no answer will come, for the reason `why`: if it is a write made
    /// inline, its outcome is unknown (it may have happened), and that is recorded now. A
    /// write whose end is recorded already keeps it.
    pub fn unanswered(&self, call: Option<&Value>, tool: &str, why: &str) {
        if let Mode::Enforce(e) = &self.mode {
            self.finish(e, call, tool, &Err(why.to_owned()));
        }
    }

    /// Record how the awaited write of `call` ended, if it is one. The lock is held until
    /// it is recorded: the bridge exits only after [`Policy::ended`], on whichever thread,
    /// so never between taking a write from the awaited ones and recording its end.
    fn finish(&self, e: &Enforce, call: Option<&Value>, tool: &str, answer: &Result<Value, String>) {
        let key = call_key(call, tool);
        let Ok(mut inline) = self.inline.lock() else { return };
        let Some(i) = inline.awaited.iter().position(|(t, _)| *t == key) else { return };
        let (_, act) = inline.awaited.remove(i);
        if let (Ok(c), Some(state)) = (crate::label::CompartmentId::new(&e.compartment), cpt_client::env::state_dir()) {
            let _ = crate::act::finish(&e.root, &state, &c, &act, answer, crate::clock::now_unix());
        }
    }

    /// Whether the answer to a write made inline is still to come.
    fn awaits(&self) -> bool {
        self.inline.lock().is_ok_and(|l| !l.awaited.is_empty())
    }

    /// The connector ended with calls unanswered: the writes made inline among them are
    /// recorded as having no answer (outcome unknown: each may have happened), now and not
    /// left as being made for ever. No write is decided after it. Under the lock throughout,
    /// as [`Policy::finish`].
    pub fn ended(&self) {
        let Mode::Enforce(e) = &self.mode else { return };
        let Ok(mut inline) = self.inline.lock() else { return };
        inline.over = true;
        if let (Ok(c), Some(state)) = (crate::label::CompartmentId::new(&e.compartment), cpt_client::env::state_dir()) {
            for (_, act) in inline.awaited.drain(..) {
                let _ = crate::act::finish(&e.root, &state, &c, &act, &Err("the connector ended before it answered".into()), crate::clock::now_unix());
            }
        }
    }

    /// Whether a `tools/call` of the name is refused, for transports that pass through
    /// without one (permissive mode). Used to decide if the bridge evaluates at all.
    pub fn enforces(&self) -> bool {
        !matches!(self.mode, Mode::Permissive)
    }
}

/// Run the bridge for a command connector: spawn `command` with `args` and the (already
/// filled) environment `env`, relaying stdio both ways. Every `tools/call` from the agent
/// is checked against `policy` before it reaches the connector; a refused call is answered
/// with a JSON-RPC error and never reaches the child.
pub fn run_stdio(command: &str, args: &[String], env: &[(String, String)], secrets: &[String], policy: std::sync::Arc<Policy>) -> Result<(), String> {
    // Found on the PATH the connector gets: this process's, else the one its settings set.
    let path = std::env::var_os("PATH").or_else(|| env.iter().rev().find(|(k, _)| k == "PATH").map(|(_, v)| v.into()));
    let program = cpt_client::platform::program(command, path.as_deref()).map_err(|e| format!("cannot start the connector: {e}"))?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    // The child inherits nothing but its own environment: not the bridge's CPT_* variables.
    // On Windows programs find themselves and their data through these (Chrome, Edge).
    for k in [
        "PATH",
        "HOME",
        "USER",
        "LANG",
        "TERM",
        "SYSTEMROOT",
        "COMSPEC",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "TEMP",
        "TMP",
    ] {
        if let Ok(v) = std::env::var(k) {
            cmd.env(k, v);
        }
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start the connector '{command}': {e}"))?;
    let mut child_in = child.stdin.take().ok_or("no stdin of the connector")?;
    let child_out = child.stdout.take().ok_or("no stdout of the connector")?;

    let out = Arc::new(Out(Mutex::new(std::io::stdout()), secrets.to_vec()));
    // The connector's answers: forwarded as they come, outcomes of calls recorded.
    let pending: Arc<std::sync::Mutex<std::collections::HashMap<Value, String>>> = Arc::default();
    // Set once the agent closed its side: the connector's end after that is the usual one.
    let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let (out, pending, policy, closing) = (out.clone(), pending.clone(), policy.clone(), closing.clone());
        std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(child_out);
            let mut why = "the connector ended before the session did".to_owned();
            loop {
                let line = match cpt_client::files::read_line_at_most(&mut reader, LINE_LIMIT as u64) {
                    Ok(Some(line)) => line,
                    Err(e) if cpt_client::files::too_large(&e).is_some() => {
                        why = too_long("the connector");
                        break;
                    }
                    Ok(None) | Err(_) => break,
                };
                if line.trim().is_empty() {
                    continue;
                }
                let Some((v, line)) = from_connector(&line) else { continue };
                // The connector's own requests have ids too: only an answer takes the call.
                if let Some(id) = v.get("id").filter(|_| answers(&v)).cloned() {
                    if let Some(tool) = pending.lock().ok().and_then(|mut p| p.remove(&id)) {
                        policy.outcome(Some(&id), &tool, line.as_bytes());
                    }
                }
                out.message(v);
            }
            // The connector ended (or closed its output): no answer can come any more,
            // whoever closed first. How its writes ended is recorded here, after the last
            // answer was read and before the bridge ends, so whoever sees it end never reads
            // them as being made. No answer is made up: what was asked may have happened.
            policy.ended();
            // While the agent still talks to it, the bridge ends with it, at once, so whoever
            // waits for an answer (an agent, `cpt act`) knows now and not after a timeout.
            if !closing.load(std::sync::atomic::Ordering::SeqCst) {
                eprintln!("cpt: {why}");
                std::process::exit(1);
            }
        })
    };

    let mut input = std::io::stdin().lock();
    let stopped = loop {
        let line = match agent_line(&mut input) {
            Ok(Some(line)) => line,
            Ok(None) => break Ok(()),
            Err(why) => break Err(why),
        };
        if line.trim().is_empty() {
            continue;
        }
        let Some(msg) = from_agent(&out, &line) else { continue };
        if let Some((tool, args)) = cpt_adapter::mcp::tool_call(&msg) {
            let tool = tool.to_owned();
            match policy.decide(msg.get("id"), &tool, &args) {
                Verdict::Pass => {}
                Verdict::Refuse(why) => {
                    out.fail(&msg, &why);
                    continue;
                }
                Verdict::Answer(text) => {
                    out.answer(&msg, &text);
                    continue;
                }
            }
            if let Some(id) = msg.get("id").cloned() {
                if let Ok(mut p) = pending.lock() {
                    p.insert(id, tool);
                }
            }
        }
        // What was decided, not the line it came in.
        if writeln!(child_in, "{msg}").and_then(|_| child_in.flush()).is_err() {
            // The connector is gone: what remains is its end, which the reader records once it
            // has read the answers that came before it.
            break Ok(());
        }
    };
    closing.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(child_in);
    // Let answers on their way arrive; a connector that hangs does not keep the bridge
    // (and the secrets in its memory) alive.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    if crate::platform::wait_until(&mut child, until).is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    // The child's end closes its stdout: answers already on their way are forwarded
    // before the bridge ends, not dropped with it.
    let _ = reader.join();
    stopped
}

/// What pairs a call with its answer: its JSON-RPC id, else (no id) its tool.
fn call_key(call: Option<&Value>, tool: &str) -> String {
    match call {
        Some(id) if !id.is_null() => format!("id:{id}"),
        _ => format!("tool:{tool}"),
    }
}

#[cfg(test)]
mod tests {
    /// On the legacy transport a request is given up once the stream said nothing for the
    /// limit since it was sent, and anything heard on the stream (a keep-alive too) gives
    /// every waiting request the whole limit again.
    #[test]
    fn a_request_is_given_up_once_the_event_stream_said_nothing_for_the_limit() {
        use std::time::{Duration, Instant};
        let (start, limit) = (Instant::now(), Duration::from_secs(600));
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut w = super::Waiting::default();
        w.sent.insert(serde_json::json!(1), (Some("write".into()), at(0)));
        w.sent.insert(serde_json::json!("b"), (None, at(300)));
        assert!(w.overdue(at(0), at(599), limit).is_empty());
        // Heard at 200: the first request waits until 800, the second (sent at 300) until 900.
        assert!(w.overdue(at(200), at(799), limit).is_empty());
        assert_eq!(w.overdue(at(200), at(800), limit), [(serde_json::json!(1), Some("write".to_owned()))]);
        assert!(w.late.contains(&serde_json::json!(1)) && w.sent.len() == 1);
        assert_eq!(w.overdue(at(200), at(900), limit), [(serde_json::json!("b"), None)]);
        assert!(w.overdue(at(200), at(5000), limit).is_empty(), "each is given up once");
        // The reader notes when it read anything.
        let heard = std::sync::Arc::new(std::sync::Mutex::new(start - Duration::from_secs(1)));
        let mut r = super::Heard(&b"x"[..], heard.clone());
        std::io::Read::read(&mut r, &mut [0u8; 4]).unwrap();
        assert!(*heard.lock().unwrap() >= start);
    }

    use super::*;

    #[test]
    fn only_the_initialize_request_is_initialize() {
        assert!(initializes(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })));
        let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "search", "arguments": { "q": "initialize" } } });
        assert!(!initializes(&call));
        assert!(!initializes(&json!({ "id": 3, "result": { "method": "initialize" } })));
    }

    #[test]
    fn url_refusal_catches_spaced_schemes_and_whitespace_in_urls() {
        let hosts = vec!["allowed.example".to_owned()];
        assert!(string_refusal(&hosts, "javascript: alert(1)").is_some());
        assert!(string_refusal(&hosts, "data: text/html,<b>x</b>").is_some());
        assert!(string_refusal(&hosts, "https://evil.example/a b").is_some());
        assert!(string_refusal(&hosts, "http://127.0.0.1:8080/x y").is_some());
        assert!(string_refusal(&hosts, "https://allowed.example/ok").is_none());
        assert!(string_refusal(&hosts, "about:blank").is_none());
    }
}
