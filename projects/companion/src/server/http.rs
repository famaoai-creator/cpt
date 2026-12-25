//! Loopback HTTP/1.1 framing, host/origin guards, and SSE streaming.

use super::SharedState;
use serde_json::{json, Value};
use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
pub const SVG_CSP: &str = "sandbox; default-src 'none'";
pub const PERMISSIONS: &str = "microphone=(self), camera=(), geolocation=(), display-capture=()";

pub const MAX_JSON_BODY: usize = 1 << 20;
pub const MAX_VOICE_BODY: usize = (16_000 * 2 * 60) + 4096;
pub const MAX_WAV_BODY: usize = 8 << 20;
pub const MAX_SSE_CLIENTS: usize = 16;

pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub csp: &'static str,
}

pub fn ok_json(v: Value) -> Response {
    Response { status: 200, content_type: "application/json; charset=utf-8", body: v.to_string().into_bytes(), csp: CSP }
}

pub fn err_json(status: u16, msg: impl Into<String>) -> Response {
    Response { status, content_type: "application/json; charset=utf-8", body: json!({ "error": msg.into() }).to_string().into_bytes(), csp: CSP }
}

pub fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        _ => "Error",
    }
}

/// The most bytes of a request's body, by its path.
fn body_limit(path: &str) -> usize {
    match path {
        "/api/lipsync-wav" => MAX_WAV_BODY,
        "/api/voice" => MAX_VOICE_BODY,
        _ => MAX_JSON_BODY,
    }
}

/// Read one HTTP request from `stream` (cpt_client::http: bounded lines, headers and body).
/// `permitted` sees the request once its headers are read, before a byte of its body is:
/// who is not let in makes the companion hold no body in memory.
pub fn read_http_request(stream: &mut TcpStream, permitted: &dyn Fn(&Request) -> Result<(), Response>) -> Result<Request, Response> {
    let cloned = stream.try_clone().map_err(|e| err_json(500, e.to_string()))?;
    let mut reader = BufReader::new(cloned);
    let refused = |(status, why): (u16, String)| err_json(status, why);
    let head = cpt_client::http::read_head(&mut reader).map_err(refused)?;
    let mut req = Request { method: head.method.clone(), path: head.path().to_owned(), headers: head.headers.clone(), body: Vec::new() };
    permitted(&req)?;
    // `permitted` asks the key of every request but a GET, so a GET carries no body.
    let limit = if req.method == "GET" { 0 } else { body_limit(&req.path) };
    req.body = cpt_client::http::read_body(&mut reader, &head, limit).map_err(refused)?;
    Ok(req)
}

/// Read one HTTP request from any buffered reader (enables socket-free parser tests).
pub fn read_http_request_from<R: Read>(reader: &mut BufReader<R>) -> Result<Request, (u16, String)> {
    let head = cpt_client::http::read_head(reader)?;
    let body = cpt_client::http::read_body(reader, &head, body_limit(head.path()))?;
    Ok(Request { method: head.method.clone(), path: head.path().to_owned(), headers: head.headers, body })
}

pub fn write_http_response(stream: &mut TcpStream, res: &Response) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nContent-Security-Policy: {}\r\nPermissions-Policy: {PERMISSIONS}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        res.status,
        status_reason(res.status),
        res.content_type,
        res.body.len(),
        res.csp
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&res.body)?;
    stream.flush()
}

/// Whether `req` carries the companion's key.
pub fn has_key(req: &Request, key: &str) -> bool {
    cpt_client::same_bytes(req.header("x-cpt-companion").unwrap_or(""), key)
}

/// The one decision cpt's local pages share (cpt_client::http::local_page), in the
/// companion's words.
pub fn check_loopback_origin(req: &Request, port: u16) -> Result<(), Response> {
    use cpt_client::http::NotLocal;
    cpt_client::http::local_page(&req.headers, port).map_err(|why| {
        err_json(
            403,
            match why {
                NotLocal::Host => "forbidden host",
                NotLocal::Origin => "forbidden origin",
                NotLocal::Site => "forbidden fetch site",
            },
        )
    })
}

struct SseGuard<'a> {
    state: &'a SharedState,
    id: u64,
}

impl Drop for SseGuard<'_> {
    fn drop(&mut self) {
        let mut subs = self.state.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        subs.retain(|(id, _)| *id != self.id);
    }
}

pub fn serve_sse(mut stream: TcpStream, state: &SharedState) {
    let (tx, rx) = mpsc::sync_channel::<Value>(64);
    let id = state.next_sub_id.fetch_add(1, Ordering::Relaxed);
    {
        let mut subs = state.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        if subs.len() >= MAX_SSE_CLIENTS {
            let _ = write_http_response(&mut stream, &err_json(429, "too many SSE clients"));
            return;
        }
        subs.push((id, tx));
    }
    let _guard = SseGuard { state, id };

    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: {CSP}\r\nPermissions-Policy: {PERMISSIONS}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n: ok\n\n"
    );
    if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }

    let (init_state, init_ev) = {
        let mut eng = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        let st = eng.base().clone();
        let ev = eng.emit_snapshot(0);
        (serde_json::to_value(&st).ok(), serde_json::to_value(&ev).ok())
    };
    for frame_val in [init_state, init_ev].into_iter().flatten() {
        let frame = format!("data: {frame_val}\n\n");
        if stream.write_all(frame.as_bytes()).is_err() || stream.flush().is_err() {
            return;
        }
    }

    loop {
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(v) => {
                let frame = format!("data: {v}\n\n");
                if stream.write_all(frame.as_bytes()).is_err() || stream.flush().is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if stream.write_all(b": keepalive\n\n").is_err() || stream.flush().is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}
