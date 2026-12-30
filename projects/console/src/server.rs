//! The GUI: a page served on 127.0.0.1 to the person's browser.
//!
//! * Only this machine: it listens on 127.0.0.1, and a request must name that host.
//! * Only this page: the address carries a random key (after `#`, so it is not sent or
//!   logged); the page sends it on every API call (`X-Cpt-Console`), and a request from
//!   another site (`Origin`) is refused.
//! * Only the page's own scripts: CSP `script-src 'self'`, no inline scripts; view scripts
//!   of extensions are served only as pinned (`[[view]]`, SHA-256).
//!
//! API (JSON): `GET /api/health` (`{"ok":true}`, 503 when the console must be restarted; with the key, as the rest), `GET /api/events` (server-sent events: what changed, where; crate::live), `GET /api/console`, `GET /api/layout/<name>?compartment=`, `GET /api/panel?layout=&index=&compartment=`,
//! `POST /api/act`, `POST /api/compartments` (cpt new), `GET|PUT /api/settings` (the file's text), `POST /api/settings/value`,
//! `PUT|DELETE /api/layouts/<name>`,
//! `POST /api/layouts/standard` (the tabs by purpose added to a file from before them), `GET|POST /api/review` (a Work's artifact, one new
//! review round), `GET /api/review/history`, `POST /api/review/frame` (a one-use address of
//! the rendered page, `GET /frame/<ticket>`, served sandboxed: no scripts).

use crate::config::{self, Config, Layout};
use crate::model::Action;
use crate::Console;
use serde_json::{json, Value};
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, RwLock};
use std::time::Duration;

const INDEX: &str = include_str!("../assets/index.html");
const CSS: &str = include_str!("../assets/app.css");
const JS: &str = include_str!("../assets/app.js");
/// The page's own modules, loaded when first used.
const MODULES: &[(&str, &str)] = &[
    ("/settings.js", include_str!("../assets/settings.js")),
    ("/accept.js", include_str!("../assets/accept.js")),
    ("/kits.js", include_str!("../assets/kits.js")),
    ("/voice.js", include_str!("../assets/voice.js")),
    ("/explore.js", include_str!("../assets/explore.js")),
    ("/grade.js", include_str!("../assets/grade.js")),
    ("/setup.js", include_str!("../assets/setup.js")),
    ("/triage.js", include_str!("../assets/triage.js")),
    ("/review.js", include_str!("../assets/review.js")),
    ("/request.js", include_str!("../assets/request.js")),
    ("/gadget.js", include_str!("../assets/gadget.js")),
];

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
/// A review's rendered page: no scripts at all (sandbox), its own inline styles, nothing
/// loaded, framed only by the console's page.
pub const FRAME_CSP: &str =
    "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
/// What the page may ask the browser for: the microphone (push-to-talk, while a key or the
/// button is held), nothing else.
pub const PERMISSIONS: &str = "microphone=(self), camera=(), geolocation=(), display-capture=()";
const MAX_BODY: usize = 1 << 20;
/// What a person gives to `cpt do` from the page: a document, not a recording.
const MAX_DO_BODY: usize = 32 << 20;
/// A spoken instruction (push-to-talk): 60 s of 16 kHz mono PCM16 and its header.
const MAX_VOICE_BODY: usize = (16_000 * 2 * 60) + 4096;

pub struct Server {
    pub listener: TcpListener,
    pub key: String,
    pub console: Arc<RwLock<Console>>,
    /// What changed, as it changes (crate::live): pushed to open pages.
    pub live: Arc<crate::live::Live>,
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn q(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }
}

pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
    /// The page's policy; the rendered page of a review is served sandboxed ([`FRAME_CSP`]).
    pub csp: &'static str,
}

fn ok_json(v: Value) -> Response {
    Response { status: 200, kind: "application/json; charset=utf-8", body: v.to_string().into_bytes(), csp: CSP }
}
fn err(status: u16, msg: impl Into<String>) -> Response {
    Response { status, kind: "application/json; charset=utf-8", body: json!({ "error": msg.into() }).to_string().into_bytes(), csp: CSP }
}

/// A request that failed while it held the console (a panic) leaves it closed for good: no
/// later request can tell what it left half done, so the answer says what mends it.
const UNUSABLE: &str = "the console is not usable (a request failed while it changed the settings): restart cpt-console";

/// How long one write to a page may wait: a page that stopped reading does not keep its
/// thread (and its place among the connections) for good.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// A word of a request for the log: no control characters (it goes to a terminal), and short.
fn shown(s: &str) -> String {
    cpt_client::clip(&s.chars().map(|c| if c.is_control() { '?' } else { c }).collect::<String>(), 200)
}

/// One line on standard error for a request that was refused or failed: the status, the
/// method and the path. Never the query, the headers or the body (a key or what the person
/// typed may be there). `why` is given for what the server itself says: a request it could
/// not read or would not take, and its own failures (5xx).
fn log_failed(status: u16, method: &str, path: &str, why: Option<&str>) {
    match why {
        Some(why) => eprintln!("cpt-console: {status} {} {}: {}", shown(method), shown(path), shown(why)),
        None => eprintln!("cpt-console: {status} {} {}", shown(method), shown(path)),
    }
}

/// The `error` an answer of this server carries.
fn error_of(r: &Response) -> Option<String> {
    serde_json::from_slice::<Value>(&r.body).ok()?["error"].as_str().map(str::to_owned)
}

/// Refuse a connection the server cannot serve now (too many, or no thread for it), with an
/// answer instead of a closed socket, and say so on standard error.
fn unavailable(mut s: TcpStream, why: &str) {
    eprintln!("cpt-console: 503 {why}");
    // Short: this runs on the accepting thread.
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    write_response(&mut s, &err(503, why));
}

fn key() -> Result<String, String> {
    cpt_client::random_hex(24)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or(()) {
                Ok(x) => {
                    out.push(x);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const MAX_ACTIVE_CONNS: usize = 64;
const MAX_SSE_CLIENTS: usize = 16;

struct ConnGuard(Arc<std::sync::atomic::AtomicUsize>);
impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// One request read from `s`: its status and the words when it is refused. `permitted` sees
/// the request once its headers are read, before a byte of its body is: who is not let in
/// (see [`allowed`]) makes the console hold no body in memory.
fn read_request(s: &mut impl Read, permitted: &dyn Fn(&Request) -> Result<(), String>) -> Result<Request, (u16, String)> {
    let mut r = BufReader::new(s);
    let head = cpt_client::http::read_head(&mut r)?;
    let max = match head.path() {
        "/api/voice" => MAX_VOICE_BODY,
        "/api/do" => MAX_DO_BODY,
        _ => MAX_BODY,
    };
    let query = head
        .query()
        .split('&')
        .filter(|x| !x.is_empty())
        .map(|kv| kv.split_once('=').map(|(k, v)| (decode(k), decode(v))).unwrap_or_else(|| (decode(kv), String::new())))
        .collect();
    let path = decode(head.path());
    let mut req = Request { method: head.method.clone(), path, query, headers: head.headers.clone(), body: Vec::new() };
    permitted(&req).map_err(|e| (403, e))?;
    req.body = cpt_client::http::read_body(&mut r, &head, max)?;
    Ok(req)
}

fn write_response(s: &mut TcpStream, r: &Response) {
    let reason = match r.status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nContent-Security-Policy: {}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nCross-Origin-Resource-Policy: same-origin\r\nPermissions-Policy: {PERMISSIONS}\r\nConnection: close\r\n\r\n",
        r.status,
        r.kind,
        r.body.len(),
        r.csp
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(&r.body);
}

impl Server {
    pub fn bind(console: Console, port: u16) -> Result<Server, String> {
        let listener = cpt_client::http::listen(port).map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
        Ok(Server { listener, key: key()?, console: Arc::new(RwLock::new(console)), live: Arc::new(crate::live::Live::default()) })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// The address to open (the key after `#`).
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/#k={}", self.port(), self.key)
    }

    pub fn serve(self) -> Result<(), String> {
        let port = self.port();
        let key = Arc::new(self.key);
        if let Ok(c) = self.console.read() {
            self.live.start(c.source.client(None));
        }
        let active_conns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let active_sse = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for s in self.listener.incoming() {
            let mut s = match s {
                Ok(s) => s,
                Err(e) => {
                    // Out of descriptors, mostly: it lasts, so wait instead of spinning.
                    eprintln!("cpt-console: a connection was not accepted: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
            };
            if active_conns.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= MAX_ACTIVE_CONNS {
                active_conns.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                unavailable(s, "too many connections at once: try again");
                continue;
            }
            let guard = ConnGuard(active_conns.clone());
            let sse = active_sse.clone();
            let console = self.console.clone();
            let key = key.clone();
            let live = self.live.clone();
            // Kept to answer on if no thread can be made (the thread's closure, and the
            // stream in it, is gone by then).
            let spare = s.try_clone();
            let started = std::thread::Builder::new().spawn(move || {
                let _guard = guard;
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = s.set_write_timeout(Some(WRITE_TIMEOUT));
                let permitted = |req: &Request| allowed(req, &key, port);
                let read = s.try_clone().map_err(|e| (400, e.to_string())).and_then(|mut from| read_request(&mut from, &permitted));
                let r = match read {
                    Ok(req) if req.method == "GET" && req.path == "/api/events" => match allowed(&req, &key, port) {
                        Ok(()) => {
                            if sse.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= MAX_SSE_CLIENTS {
                                sse.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                                log_failed(429, &req.method, &req.path, Some("too many event streams"));
                                err(429, "too many event streams")
                            } else {
                                let _sse_guard = ConnGuard(sse);
                                return events(&mut s, &live, EVENTS_QUIET);
                            }
                        }
                        Err(e) => {
                            log_failed(403, &req.method, &req.path, Some(&e));
                            err(403, e)
                        }
                    },
                    Ok(req) => {
                        let r = handle(&console, &key, port, &req);
                        if r.status >= 400 {
                            // What a handler refuses (4xx) may quote the request; its own
                            // failures and the refusal of the request itself (403) do not.
                            let why = if r.status >= 500 || r.status == 403 { error_of(&r) } else { None };
                            log_failed(r.status, &req.method, &req.path, why.as_deref());
                        }
                        r
                    }
                    Err((status, e)) => {
                        eprintln!("cpt-console: {status} a request was not read: {}", shown(&e));
                        err(status, e)
                    }
                };
                write_response(&mut s, &r);
            });
            if let Err(e) = started {
                let why = format!("no thread for this connection ({e}): try again");
                match spare {
                    Ok(s) => unavailable(s, &why),
                    Err(_) => eprintln!("cpt-console: 503 {why}"),
                }
            }
        }
        Ok(())
    }
}

/// The longest a page's event stream stays open: it connects again (and is checked again).
const EVENTS_FOR: Duration = Duration::from_secs(30 * 60);

/// How long a page's event stream says nothing before a comment is written to it.
const EVENTS_QUIET: Duration = Duration::from_secs(20);

/// `GET /api/events`: server-sent events, one `changed` per batch of changes (where they
/// were: crate::live), and a comment after `quiet` (20 s) without one, so a dead page is
/// noticed (the write fails).
/// Says nothing of what changed: the page reads its panels through the API as on a refresh.
fn events(s: &mut impl Write, live: &crate::live::Live, quiet: Duration) {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {CSP}\r\nConnection: close\r\n\r\n"
    );
    // Taken before `hello` goes out: a change that comes as it is written is after `seen`,
    // so it is told (taken later, it would be part of `seen` and never told).
    let mut seen = live.seq();
    let hello = json!({ "following": live.following() });
    if s.write_all(format!("{head}event: hello\ndata: {hello}\n\n").as_bytes()).is_err() {
        return;
    }
    let _ = s.flush();
    let until = std::time::Instant::now() + EVENTS_FOR;
    while std::time::Instant::now() < until {
        let out = match live.wait(seen, quiet) {
            Some(first) => {
                // Changes come in bursts (a turn writes several lines): one message for them.
                std::thread::sleep(Duration::from_millis(250));
                let c = live.wait(seen, Duration::ZERO).unwrap_or(first);
                seen = c.seq;
                format!("event: changed\ndata: {}\n\n", c.json())
            }
            None => ": still here\n\n".to_owned(),
        };
        if s.write_all(out.as_bytes()).and_then(|_| s.flush()).is_err() {
            return;
        }
    }
}

/// Whether a request may be answered: this host, no other site, and (for the API) the key.
pub fn allowed(req: &Request, key: &str, port: u16) -> Result<(), String> {
    use cpt_client::http::NotLocal;
    // The one decision cpt's local pages share (cpt_client::http::local_page).
    cpt_client::http::local_page(&req.headers, port).map_err(|why| match why {
        NotLocal::Host => format!("host {:?} is not this console", req.header("host").unwrap_or_default()),
        NotLocal::Origin => format!("requests from {} are refused", req.header("origin").unwrap_or_default()),
        NotLocal::Site => "requests from another site are refused".to_owned(),
    })?;
    if req.path.starts_with("/api/") && !cpt_client::same_bytes(req.header("x-cpt-console").unwrap_or_default(), key) {
        return Err("the console's key is missing or wrong: open the address cpt-console printed".into());
    }
    Ok(())
}

fn body_json(req: &Request) -> Result<Value, Response> {
    serde_json::from_slice(&req.body).map_err(|e| err(400, format!("the body is not JSON: {e}")))
}

/// The settings file's text (the defaults when there is none yet).
fn settings_text(c: &Console) -> String {
    std::fs::read_to_string(&c.path).unwrap_or_else(|_| config::DEFAULT.to_owned())
}

/// Write `text` as the settings, if it holds; then read it again.
fn save_settings(console: &RwLock<Console>, text: &str) -> Response {
    let mut c = match console.write() {
        Ok(c) => c,
        Err(_) => return err(500, UNUSABLE),
    };
    let parsed = match Config::parse(text) {
        Ok(p) => p,
        Err(e) => return err(400, format!("not saved: {e}")),
    };
    let problems = parsed.problems(&c.panel_names());
    if !problems.is_empty() {
        return ok_json(json!({ "saved": false, "problems": problems }));
    }
    if let Some(d) = c.path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Err(e) = cpt_client::files::replace(&c.path, text.as_bytes()) {
        return err(500, format!("{}: {e}", c.path.display()));
    }
    match c.reload() {
        Ok(()) => ok_json(json!({ "saved": true, "problems": c.problems() })),
        Err(e) => err(500, e),
    }
}

/// Only a console that acts for the person reads or changes the operator's files.
fn for_the_person(c: &Console) -> Result<(), String> {
    if !c.source.acts() {
        return Err("this console acts for no one: start it at a terminal to change the operator's files".into());
    }
    Ok(())
}

/// One of the operator's files as cpt reads it (`cpt config get`): cpt says which files
/// these are and where they are.
pub(crate) fn read_operator(c: &Console, file: &str) -> Result<Value, String> {
    for_the_person(c)?;
    c.source.client(None).config_get(file).map_err(|e| e.to_string())
}

/// `cpt config put` of the edit form for one of the operator's files, as the person: the
/// fragment merged into the file as it is under its lock, all of it or nothing. The page's
/// answer: saved (it then waits for the person's accept), or not, with what the file already
/// says differently (`conflicts`, and in words in `problems`).
pub(crate) fn merge_operator(c: &Console, file: &str, merge: Option<&str>, remove: &Value, if_sha256: Option<&str>) -> Result<Value, String> {
    for_the_person(c)?;
    let v = c.source.client(None).config_merge(file, merge, remove, if_sha256, true).map_err(|e| e.message)?;
    if let Some(was) = if_sha256 {
        crate::own::wrote(file, was, v["sha256"].as_str().unwrap_or_default());
    }
    merge_answer(file, &v)
}

/// [`merge_operator`] of what the file does not have: what the person set otherwise stays as
/// it is, and is told back as `kept` (they saw it before they asked).
pub(crate) fn merge_missing(c: &Console, file: &str, merge: &str) -> Result<Value, String> {
    for_the_person(c)?;
    let v = c.source.client(None).config_merge(file, Some(merge), &json!([]), None, false).map_err(|e| e.message)?;
    let kept: Vec<&Value> = v["conflicts"].as_array().into_iter().flatten().map(|x| &x["path"]).collect();
    Ok(json!({ "saved": true, "accept": true, "kept": kept }))
}

fn merge_answer(file: &str, v: &Value) -> Result<Value, String> {
    let conflicts = v["conflicts"].as_array().ok_or_else(|| {
        format!("cpt config put did not say whether {file} already says something else: look at it with cpt config get {file} before saving again")
    })?;
    if conflicts.is_empty() {
        return Ok(json!({ "saved": true, "accept": true }));
    }
    let said = |c: &Value, k: &str| c[k].as_str().unwrap_or_default().to_owned();
    let problems: Vec<String> =
        conflicts.iter().map(|c| format!("{file} {}: {} (asked: {})", said(c, "path"), said(c, "existing"), said(c, "requested"))).collect();
    Ok(json!({ "saved": false, "conflicts": conflicts, "problems": problems }))
}

/// Write one of the operator's files through cpt (`cpt config put`): cpt checks the text as
/// it reads that file and writes it whole; it then waits for the person's `cpt ext accept`.
/// `if_sha256`: the sha256 it was read with (`""`: none), so a change made meanwhile stays.
/// Where it wrote and the new sha256; an answer that does not say where is an error.
pub(crate) fn write_operator(c: &Console, file: &str, text: &str, if_sha256: Option<&str>) -> Result<(std::path::PathBuf, String), String> {
    for_the_person(c)?;
    let v = c.source.client(None).config_put(file, text, if_sha256).map_err(|e| e.message)?;
    // Without the sha256 it was read with, what it was written over is not known.
    crate::own::wrote(file, if_sha256.unwrap_or("?"), v["sha256"].as_str().unwrap_or_default());
    match v["path"].as_str().filter(|p| !p.is_empty()) {
        Some(p) => Ok((std::path::PathBuf::from(p), v["sha256"].as_str().unwrap_or_default().to_owned())),
        None => Err(format!("cpt config put did not say where it wrote {file}: look at it with cpt config get {file} before saving again")),
    }
}

/// The settings forms found beside this console's build, with how they stand against the
/// governed registration. They are read as data only; installing one is a separate explicit
/// operation and still waits for the person's accept.
fn available_forms(c: &Console) -> Result<Value, String> {
    let client = c.source.client(None);
    let (registration, _) = crate::project_panel::registration_of(&client)?;
    let views = crate::project_panel::registered_views(&registration).map_err(|e| format!("ext/console.toml: {e}"))?;
    let config = crate::source::config_folder(&c.source.exe)?;
    let mut items = Vec::new();
    for path in crate::project_panel::discovered_form_files() {
        match crate::project_panel::read_contribution(&path, &views) {
            Ok(contribution) => {
                let crate::project_panel::Body::Form(form) = &contribution.body else { continue };
                let installation = crate::project_panel::installation_status(&contribution, &registration, &config)?;
                items.push(json!({
                    "project": contribution.project,
                    "title": form.title,
                    "description": form.description,
                    "roles": form.roles,
                    "settings_file": form.file,
                    "path": path,
                    "state": installation.state.word(),
                    "sha256": installation.sha256,
                    "form": form,
                    "settings": crate::flows::form_settings(c, form),
                }));
            }
            Err(e) => items.push(json!({ "path": path, "error": e })),
        }
    }
    Ok(json!({ "person": c.source.acts(), "items": items }))
}

/// Install one discovered settings form. The contribution itself was checked again from
/// disk just now; the copy and its registration go through cpt as governed operator files.
fn install_available_form(c: &Console, b: &Value) -> Result<Value, String> {
    for_the_person(c)?;
    let contribution = available_contribution(c, b)?;
    let done = crate::project_panel::install_contribution_with_layout(&contribution, &c.path, &OnPage(c), false)?;
    Ok(json!({ "saved": true, "accept": true, "project": contribution.project, "sha256": done.sha256, "path": done.registration }))
}

/// The operator's files as a save on this page reads and writes them.
pub(crate) struct OnPage<'a>(pub &'a Console);

impl crate::project_panel::OperatorFiles for OnPage<'_> {
    fn get(&self, file: &str) -> Result<Option<(String, String)>, String> {
        self.0.source.client(None).get(file)
    }
    fn put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> Result<std::path::PathBuf, String> {
        let was = match if_sha256 {
            Some(h) => h.to_owned(),
            None => self.get(file)?.unwrap_or_default().1,
        };
        write_operator(self.0, file, text, Some(&was)).map(|(p, _)| p)
    }
}

/// The discovered form `{project, sha256}` names, read and checked again from disk.
pub(crate) fn available_contribution(c: &Console, b: &Value) -> Result<crate::project_panel::Contribution, String> {
    let project = b["project"].as_str().ok_or("project")?;
    let client = c.source.client(None);
    let (registration, _) = crate::project_panel::registration_of(&client)?;
    let views = crate::project_panel::registered_views(&registration).map_err(|e| format!("ext/console.toml: {e}"))?;
    let expected = b["sha256"].as_str().ok_or("choose a form from the current list")?;
    let mut found = None;
    for path in crate::project_panel::discovered_form_files() {
        // Another project's broken form must not block this one. Match the exact
        // bytes shown in the list even when two builds offer the same project.
        let Ok(contribution) = crate::project_panel::read_contribution(&path, &views) else { continue };
        if contribution.project == project && matches!(contribution.body, crate::project_panel::Body::Form(_)) && contribution.sha256()? == expected {
            found = Some(contribution);
            break;
        }
    }
    found.ok_or_else(|| format!("settings form for {project:?} changed or disappeared: refresh the list"))
}

/// Read cpt's state again after a change the console asked it to make. Extensions are part
/// of that state: accepting them, or writing an operator's file that now waits for accept,
/// must not leave the running console drawing what it read before.
fn reload_after_change(console: &RwLock<Console>) {
    if let Ok(mut c) = console.write() {
        let _ = c.reload();
    }
}

/// [`mutate_setting`] of a change to the operator's files the person makes on the page: what
/// it wrote takes effect with it (see [`crate::own`]).
fn save_operator(console: &RwLock<Console>, change: impl FnOnce(&Console) -> Result<Value, String>) -> Response {
    mutate_setting(console, |c| crate::own::save(c, change))
}

/// Run one settings change as the console's person and, only when it was written, read
/// cpt's state again. Every settings write goes through this one shape so a saved change
/// cannot leave the running console drawing yesterday's extensions or compartments.
fn mutate_setting(console: &RwLock<Console>, change: impl FnOnce(&Console) -> Result<Value, String>) -> Response {
    let (out, changed) = match console.read() {
        Ok(c) => match change(&c) {
            Ok(v) => (ok_json(v), true),
            Err(e) => (ok_json(json!({ "saved": false, "problems": [e] })), false),
        },
        Err(_) => (err(500, UNUSABLE), false),
    };
    if changed {
        reload_after_change(console);
    }
    out
}

pub fn handle(console: &RwLock<Console>, key: &str, port: u16, req: &Request) -> Response {
    if let Err(e) = allowed(req, key, port) {
        return err(403, e);
    }
    let read = || console.read().map_err(|_| err(500, UNUSABLE));
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => Response { status: 200, kind: "text/html; charset=utf-8", body: INDEX.as_bytes().to_vec(), csp: CSP },
        ("GET", "/app.css") => Response { status: 200, kind: "text/css; charset=utf-8", body: CSS.as_bytes().to_vec(), csp: CSP },
        ("GET", "/app.js") => Response { status: 200, kind: "text/javascript; charset=utf-8", body: JS.as_bytes().to_vec(), csp: CSP },
        ("GET", p) if MODULES.iter().any(|(m, _)| *m == p) => {
            let body = MODULES.iter().find(|(m, _)| *m == p).map(|(_, b)| b.as_bytes().to_vec()).unwrap_or_default();
            Response { status: 200, kind: "text/javascript; charset=utf-8", body, csp: CSP }
        }
        ("GET", p) if p.starts_with("/ui/") => match crate::ui_assets::FILES.iter().find(|(f, _, _)| p["/ui/".len()..] == **f) {
            Some((_, kind, body)) => Response { status: 200, kind, body: body.to_vec(), csp: CSP },
            None => err(404, "no such file"),
        },
        ("GET", p) if p.starts_with("/views/") && p.ends_with(".js") => {
            let name = &p["/views/".len()..p.len() - 3];
            match read() {
                Ok(c) => match c.ext.view_script(name) {
                    Ok(b) => Response { status: 200, kind: "text/javascript; charset=utf-8", body: b, csp: CSP },
                    Err(e) => {
                        Response { status: 404, kind: "text/javascript; charset=utf-8", body: format!("console.error({})", json!(e)).into_bytes(), csp: CSP }
                    }
                },
                Err(r) => r,
            }
        }
        // Whether the console answers at all, for the page and for a program that holds its
        // key: nothing else is said. (Without the key it is refused above like every
        // `/api/` path; that refusal already shows the listener is alive.)
        ("GET", "/api/health") => match read() {
            Ok(_) => ok_json(json!({ "ok": true })),
            Err(_) => err(503, UNUSABLE),
        },
        ("GET", "/api/console") => match read() {
            Ok(c) => ok_json(c.describe()),
            Err(r) => r,
        },
        ("GET", "/api/pulse") => match read() {
            Ok(c) => ok_json(crate::panels::pulse(&c.reading(req.q("refresh")), req.q("compartment"), &c.config.layout_panels())),
            Err(r) => r,
        },
        ("GET", "/api/triage") => match read() {
            Ok(c) => {
                let ask = crate::panels::Ask {
                    kind: "triage".into(),
                    locale: c.config.locale.clone(),
                    compartment: req.q("compartment").map(str::to_owned),
                    surface: c.config.surface.clone().filter(|_| c.ext.surface),
                    layouts: c.config.layout_panels(),
                    person: c.source.acts(),
                    ..Default::default()
                };
                ok_json(crate::panels::triage(&c.source, &ask))
            }
            Err(r) => r,
        },
        ("GET", p) if p.starts_with("/api/layout/") => {
            let name = &p["/api/layout/".len()..];
            match read() {
                Ok(c) => match c.layout(name, req.q("compartment")) {
                    Ok(ps) => ok_json(json!({ "layout": name, "panels": ps.iter().map(|(s, p)| json!({ "spec": s, "panel": p })).collect::<Vec<_>>() })),
                    Err(e) => err(404, e),
                },
                Err(r) => r,
            }
        }
        ("GET", "/api/panel") => {
            let (Some(layout), Some(i)) = (req.q("layout"), req.q("index").and_then(|i| i.parse::<usize>().ok())) else {
                return err(400, "layout and index");
            };
            match read() {
                Ok(c) => match c.config.layout.get(layout).and_then(|l| l.panel.get(i)) {
                    Some(spec) => ok_json(json!({ "spec": spec, "panel": c.panel_from(&c.reading(req.q("refresh")), spec, req.q("compartment")) })),
                    None => err(404, format!("no panel {i} in layout {layout}")),
                },
                Err(r) => r,
            }
        }
        ("POST", "/api/queue/question") => {
            let body = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            match read() {
                Ok(c) => match crate::panels::graded_question(&c.source, &body) {
                    Ok(v) => ok_json(v),
                    Err(e) => err(409, e),
                },
                Err(r) => r,
            }
        }
        ("POST", "/api/queue/grade") => {
            let body = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            match read() {
                Ok(c) => match crate::panels::save_grade(&c.source, &body) {
                    Ok(()) => ok_json(json!({"saved":true})),
                    Err(e) => err(409, e),
                },
                Err(r) => r,
            }
        }
        ("POST", "/api/act") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let action: Action = match serde_json::from_value(b["action"].clone()) {
                Ok(a) => a,
                Err(e) => return err(400, format!("not an action: {e}")),
            };
            // Of the person's commands, accepting extensions is the one that changes what
            // this console has loaded. Work and decisions are read from cpt when a panel is drawn.
            let person = matches!(&action, Action::Person { argv, .. } if argv.len() >= 2 && argv[0] == "ext" && argv[1] == "accept");
            let out = match read() {
                Ok(c) => match crate::actions::act(&c.source, &c.ext, c.config.surface.as_deref(), &action, &b["input"], &c.config.locale) {
                    Ok(v) => ok_json(v),
                    Err(e) => err(409, e),
                },
                Err(r) => r,
            };
            if person && out.status == 200 {
                reload_after_change(console);
            }
            out
        }
        ("GET", p) if p.starts_with("/frame/") => match crate::review::frame_page(&p["/frame/".len()..]) {
            Ok(body) => Response { status: 200, kind: "text/html; charset=utf-8", body, csp: FRAME_CSP },
            Err(e) => err(404, e),
        },
        ("GET", "/api/review" | "/api/review/history") => {
            let (Some(c), Some(w)) = (req.q("compartment"), req.q("work")) else {
                return err(400, "compartment and work");
            };
            match read() {
                Ok(con) => {
                    let ja = con.config.locale != "en";
                    let r = if req.path.ends_with("/history") {
                        crate::review::target(&con.source, c, w).map(|t| crate::review::history(&t))
                    } else {
                        crate::review::view(&con.source, c, w, ja)
                    };
                    match r {
                        Ok(v) => ok_json(v),
                        Err(e) => err(409, e),
                    }
                }
                Err(r) => r,
            }
        }
        ("POST", "/api/review" | "/api/review/frame") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let (Some(c), Some(w)) = (b["compartment"].as_str(), b["work"].as_str()) else {
                return err(400, "compartment and work");
            };
            match read() {
                Ok(con) => {
                    let r = if req.path.ends_with("/frame") {
                        crate::review::target(&con.source, c, w)
                            .and_then(|t| crate::review::frame_ticket(&t))
                            .map(|t| json!({ "frame": format!("/frame/{t}") }))
                    } else {
                        crate::review::save(&con.source, c, w, &b, &crate::clock_now(), con.config.locale != "en")
                    };
                    match r {
                        Ok(v) => ok_json(v),
                        Err(e) => err(409, e),
                    }
                }
                Err(r) => r,
            }
        }
        ("GET", "/api/operator") => match read() {
            Ok(c) => match c.source.json(None, &["ext", "files"], "cpt.ext-files/1") {
                Ok(v) => ok_json(
                    json!({ "files": v["items"], "config": v["config"], "person": c.source.acts(), "status": c.source.json(None, &["ext", "status"], "cpt.ext-status/1").ok() }),
                ),
                Err(e) => err(409, e),
            },
            Err(r) => r,
        },
        // What the person is asked to accept, item by item.
        ("GET", "/api/operator/changes") => match read() {
            Ok(c) => match for_the_person(&c).and_then(|()| c.source.json(None, &["ext", "changes"], "cpt.ext-changes/1")) {
                Ok(v) => ok_json(crate::explain::changes(&v, c.config.locale != "en")),
                Err(e) => err(409, e),
            },
            Err(r) => r,
        },
        ("GET", "/api/operator/file") => match read() {
            Ok(c) => match read_operator(&c, req.q("file").unwrap_or_default()) {
                Ok(v) => ok_json(
                    json!({ "file": v["file"], "path": v["path"], "text": v["text"].as_str().unwrap_or_default(), "exists": v["exists"], "sha256": v["sha256"].as_str().unwrap_or_default() }),
                ),
                Err(e) => err(400, e),
            },
            Err(r) => r,
        },
        ("PUT", "/api/operator/file") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let (Some(file), Some(text)) = (b["file"].as_str(), b["text"].as_str()) else {
                return err(400, "file and text");
            };
            save_operator(console, |c| {
                write_operator(c, file, text, b["if_sha256"].as_str()).map(|(p, sha256)| json!({ "saved": true, "path": p, "sha256": sha256 }))
            })
        }
        ("GET", "/api/extensions") => match read() {
            Ok(c) => match crate::ext_setup::inventory(&c) {
                Ok(v) => ok_json(v),
                Err(e) => err(409, e),
            },
            Err(r) => r,
        },
        ("POST", "/api/extensions/panel" | "/api/extensions/panels" | "/api/extensions/voice") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            save_operator(console, |c| {
                for_the_person(c)?;
                if req.path.ends_with("/panels") {
                    crate::ext_setup::put_panels(c, &b)
                } else if req.path.ends_with("/panel") {
                    crate::ext_setup::put_panel(c, &b)
                } else {
                    crate::ext_setup::put_voice(c, &b)
                }
            })
        }
        ("GET", "/api/llms") => match read() {
            Ok(c) => {
                let conn = c.source.json(None, &["connections"], "cpt.connections/1");
                ok_json(json!({
                    "person": c.source.acts(),
                    "agents": c.source.json(None, &["agents"], "cpt.agents/1").ok(),
                    "connections": conn.as_ref().ok().map(|v| v["items"].clone()),
                    "file": conn.as_ref().ok().map(|v| v["file"].clone()),
                    "error": conn.err(),
                    "detected": c.source.json(None, &["llms"], "cpt.llms/1").ok().map(|v| v["items"].clone()),
                    "models": c.source.json(None, &["models"], "cpt.models/1").ok(),
                    "status": c.source.json(None, &["ext", "status"], "cpt.ext-status/1").ok(),
                }))
            }
            Err(r) => r,
        },
        ("PUT", "/api/llms") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            save_operator(console, |c| crate::settings::put_llm(c, &b))
        }
        ("PUT", "/api/models") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            save_operator(console, |c| crate::settings::put_window(c, &b))
        }
        ("POST", "/api/compartments") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            // The sidebar and settings read the compartments from this console; cpt is read
            // again rather than adding what the request merely meant to make.
            mutate_setting(console, |c| crate::settings::new_compartment(c, &b))
        }
        ("POST", "/api/secret-setup") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let (source, lang) = match read() {
                Ok(c) => (c.source.clone(), if c.config.locale == "en" { "en" } else { "ja" }),
                Err(r) => return r,
            };
            match crate::settings::secret_setup(&source, lang, &b) {
                Ok(v) => ok_json(v),
                Err(e) => err(409, e),
            }
        }
        ("POST", "/api/connector-setup") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let answer = match read() {
                Ok(c) => crate::settings::connector_setup(&c, &b),
                Err(r) => return r,
            };
            match answer {
                Ok(v) => {
                    // Applied: connections.toml may wait for accept and the label changed.
                    if v["applied"] == true {
                        reload_after_change(console);
                    }
                    ok_json(v)
                }
                Err(e) => err(409, e),
            }
        }
        ("GET", "/api/labels") => match read() {
            Ok(c) => match c.source.json(None, &["label", "show"], "cpt.labels/1") {
                Ok(v) => ok_json(json!({ "items": v["items"], "person": c.source.acts(),
                    "names": c.source.json(None, &["connections"], "cpt.connections/1").ok().map(|v| v["items"].clone()) })),
                Err(e) => err(409, e),
            },
            Err(r) => r,
        },
        ("POST", p) if p.starts_with("/api/labels/") && p.ends_with("/check") => {
            let id = &p["/api/labels/".len()..p.len() - "/check".len()];
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            match read() {
                Ok(c) => match crate::flows::label_check(&c, id, &b) {
                    Ok(v) => ok_json(v),
                    Err(e) => ok_json(json!({ "ok": false, "error": e })),
                },
                Err(r) => r,
            }
        }
        ("GET", "/api/guide") => match read() {
            Ok(c) => {
                let mut args = vec!["guide"];
                if let Some(id) = req.q("compartment") {
                    args.extend(["--compartment", id]);
                }
                match c.source.json(None, &args, "cpt.guide/1") {
                    Ok(v) => ok_json(v),
                    Err(e) => err(409, e),
                }
            }
            Err(r) => r,
        },
        ("GET", "/api/kits") => match read() {
            Ok(c) => match crate::flows::kits(&c, req.q("compartment")) {
                Ok(v) => ok_json(v),
                Err(e) => err(409, e),
            },
            Err(r) => r,
        },
        ("POST", p @ ("/api/kits/adopt" | "/api/kits/drop")) => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            mutate_setting(console, |c| if p.ends_with("adopt") { crate::flows::adopt(c, &b) } else { crate::flows::drop_file(c, &b) })
        }
        ("POST", "/api/do") => {
            let (ask, file) = match crate::ask::request(&req.body) {
                Ok(r) => r,
                Err(e) => return err(400, e),
            };
            if ask.apply.is_some() {
                return mutate_setting(console, |c| crate::ask::start(c, &ask, file));
            }
            match read() {
                Ok(c) => match crate::ask::plan(&c, &ask, file) {
                    Ok(v) => ok_json(v),
                    Err(e) => err(409, e),
                },
                Err(r) => r,
            }
        }
        ("GET", "/api/forms/available") => match read() {
            Ok(c) => match available_forms(&c) {
                Ok(v) => ok_json(v),
                Err(e) => err(409, e),
            },
            Err(r) => r,
        },
        ("POST", "/api/forms/install") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            save_operator(console, |c| install_available_form(c, &b))
        }
        ("POST", "/api/forms/setup") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            save_operator(console, |c| crate::flows::setup_form(c, &b))
        }
        ("GET", "/api/forms") => match read() {
            Ok(c) => ok_json(crate::flows::forms(&c)),
            Err(r) => r,
        },
        ("POST", p) if p.starts_with("/api/forms/") && p.ends_with("/roles") => {
            let name = &p["/api/forms/".len()..p.len() - "/roles".len()];
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            mutate_setting(console, |c| crate::flows::form_roles(c, name, &b))
        }
        ("PUT", p) if p.starts_with("/api/forms/") => {
            let name = &p["/api/forms/".len()..];
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            save_operator(console, |c| crate::flows::put_form(c, name, &b))
        }
        // Push-to-talk: the WAV the page made (16 kHz mono), transcribed by the registered
        // program; the audio is not kept here, only the text goes back to the page.
        ("POST", "/api/voice") => {
            if !req.header("content-type").is_some_and(|t| t.starts_with("audio/wav")) {
                return err(400, "a 16 kHz mono WAV (Content-Type: audio/wav)");
            }
            if req.body.len() > MAX_VOICE_BODY {
                return err(400, "a spoken instruction is at most 60 seconds");
            }
            match read() {
                Ok(c) => match c.ext.transcribe(&c.source, &req.body, req.q("compartment")) {
                    Ok(v) => ok_json(json!({ "text": v["text"], "duration_ms": v["duration_ms"], "provider": v["provider"] })),
                    Err(e) => err(409, e),
                },
                Err(r) => r,
            }
        }
        ("PUT", p) if p.starts_with("/api/labels/") => {
            let id = &p["/api/labels/".len()..];
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            mutate_setting(console, |c| crate::settings::put_label(c, id, &b))
        }
        ("GET", "/api/settings") => match read() {
            Ok(c) => ok_json(json!({ "text": settings_text(&c), "path": c.path, "exists": c.path.is_file() })),
            Err(r) => r,
        },
        ("PUT", "/api/settings") => match body_json(req) {
            Ok(b) => match b["text"].as_str() {
                Some(t) => save_settings(console, t),
                None => err(400, "text"),
            },
            Err(r) => r,
        },
        ("POST", "/api/settings/value") => {
            let b = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let Some(k) = b["key"].as_str() else {
                return err(400, "key");
            };
            const SETTABLE: &[&str] = &[
                "start",
                "locale",
                "surface",
                "look.theme",
                "look.style",
                "look.density",
                "look.accent",
                "look.font_scale",
                "refresh.seconds",
                "refresh.paused",
            ];
            if !SETTABLE.contains(&k) && !k.starts_with("keys.") {
                return err(400, format!("{k} is changed in the file (settings: {})", SETTABLE.join(", ")));
            }
            let text = match read() {
                Ok(c) => settings_text(&c),
                Err(r) => return r,
            };
            match config::set_value(&text, k, &b["value"]) {
                Ok(t) => save_settings(console, &t),
                Err(e) => err(400, e),
            }
        }
        ("POST", "/api/layouts/standard") => {
            let text = match read() {
                Ok(c) => settings_text(&c),
                Err(r) => return r,
            };
            match config::standard_layouts(&text) {
                Ok(t) => save_settings(console, &t),
                Err(e) => err(400, e),
            }
        }
        (m @ ("PUT" | "DELETE"), p) if p.starts_with("/api/layouts/") => {
            let name = &p["/api/layouts/".len()..];
            let text = match read() {
                Ok(c) => settings_text(&c),
                Err(r) => return r,
            };
            let new = if m == "DELETE" {
                config::remove_layout(&text, name)
            } else {
                match body_json(req).and_then(|b| serde_json::from_value::<Layout>(b["layout"].clone()).map_err(|e| err(400, format!("not a layout: {e}")))) {
                    Ok(l) => config::set_layout(&text, name, &l),
                    Err(r) => return r,
                }
            };
            match new {
                Ok(t) => save_settings(console, &t),
                Err(e) => err(400, e),
            }
        }
        ("GET" | "POST" | "PUT" | "DELETE", _) => err(404, format!("no {} {}", req.method, req.path)),
        _ => err(405, "method"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::Live;

    /// A page's end of the stream: a change is noted the moment `hello` is written to it
    /// (the worst order, every time), and it is gone after two more messages.
    struct Page {
        live: Arc<Live>,
        got: Vec<String>,
    }

    impl Write for Page {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.got.len() >= 2 {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            let text = String::from_utf8_lossy(b).into_owned();
            if text.contains("event: hello\n") {
                self.live.note(&json!({ "tool": "cpt work", "compartment": "acme" }));
            }
            self.got.push(text);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn what_is_logged_of_a_request_has_no_control_characters_and_is_short() {
        assert_eq!(shown("/api/x\u{1b}[2J\r\nfake line"), "/api/x?[2J??fake line");
        assert_eq!(shown(&"a".repeat(500)).chars().count(), 201);
        assert_eq!(error_of(&err(500, UNUSABLE)).as_deref(), Some(UNUSABLE));
    }

    #[test]
    fn a_change_that_comes_as_hello_goes_out_is_told() {
        let live = Arc::new(Live::default());
        // One before the page connects: not told (the page reads its panels after it).
        live.note(&json!({ "tool": "cpt work", "compartment": "before" }));
        let mut page = Page { live: live.clone(), got: Vec::new() };
        events(&mut page, &live, Duration::from_millis(50));
        assert!(page.got[0].ends_with("event: hello\ndata: {\"following\":false}\n\n"), "{:?}", page.got);
        let second = page.got.get(1).map(String::as_str).unwrap_or_default();
        assert!(second.starts_with("event: changed\n") && second.contains("\"compartments\":[\"acme\"]"), "{:?}", page.got);
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;

    /// Bytes to read, counting how many were taken.
    struct Wire<'a>(&'a [u8], usize);
    impl Read for Wire<'_> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = b.len().min(self.0.len() - self.1);
            b[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            Ok(n)
        }
    }

    const KEY: &str = "0123456789abcdef";

    /// The body of the request read, or why it was not.
    fn read(text: &str) -> Result<Vec<u8>, (u16, String)> {
        read_request(&mut Wire(text.as_bytes(), 0), &|r| allowed(r, KEY, 4000)).map(|r| r.body)
    }

    fn post(headers: &str, body: &str) -> String {
        format!("POST /api/do HTTP/1.1\r\nHost: 127.0.0.1:4000\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len())
    }

    #[test]
    fn who_is_not_let_in_sends_no_body() {
        let ok = read(&post(&format!("X-Cpt-Console: {KEY}\r\n"), "{}")).unwrap();
        assert_eq!(ok, b"{}");
        // No key: refused on the headers. The body it announces (far more than was sent) is
        // neither waited for nor given room.
        let unkeyed = "POST /api/do HTTP/1.1\r\nHost: 127.0.0.1:4000\r\nContent-Length: 33554432\r\n\r\n";
        let (status, why) = read(unkeyed).unwrap_err();
        assert_eq!(status, 403, "{why}");
        assert!(why.contains("key"), "{why}");
        // Another name for this machine, and a page of another site.
        assert_eq!(read(&post("X-Cpt-Console: 0123456789abcdef\r\n", "{}").replace("127.0.0.1:4000", "evil.example:4000")).unwrap_err().0, 403);
        for site in ["cross-site", "same-site"] {
            let e = read(&post(&format!("X-Cpt-Console: {KEY}\r\nSec-Fetch-Site: {site}\r\n"), "{}")).unwrap_err();
            assert_eq!(e.0, 403, "{site}: {e:?}");
        }
        for site in ["same-origin", "none"] {
            assert!(read(&post(&format!("X-Cpt-Console: {KEY}\r\nSec-Fetch-Site: {site}\r\n"), "{}")).is_ok(), "{site}");
        }
    }

    #[test]
    fn a_body_whose_end_is_not_plain_is_not_read() {
        let key = format!("X-Cpt-Console: {KEY}\r\n");
        for extra in ["Transfer-Encoding: chunked\r\n", "Content-Length: 2\r\n"] {
            let (status, why) = read(&post(&format!("{key}{extra}"), "{}")).unwrap_err();
            assert_eq!(status, 400, "{why}");
        }
        let (status, why) = read(&format!("POST /api/do HTTP/1.1\r\nHost: 127.0.0.1:4000\r\n{key}Content-Length: two\r\n\r\n")).unwrap_err();
        assert_eq!(status, 400);
        assert!(why.contains("not a number"), "{why}");
    }
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    #[test]
    fn a_merge_cpt_did_not_write_is_not_said_to_be_saved() {
        let v = merge_answer("connections.toml", &json!({ "written": true, "conflicts": [] })).unwrap();
        assert_eq!(v, json!({ "saved": true, "accept": true }));
        let conflicts = json!([{ "path": "dev.command", "existing": "\"python3.11\"", "requested": "\"python3\"" }]);
        let v = merge_answer("connections.toml", &json!({ "written": false, "conflicts": conflicts })).unwrap();
        assert_eq!((&v["saved"], &v["conflicts"]), (&json!(false), &conflicts));
        assert!(v["problems"][0].as_str().unwrap().contains("dev.command"), "{v}");
        assert!(merge_answer("connections.toml", &json!({ "written": true })).is_err(), "an answer that does not say is no success");
    }
}
