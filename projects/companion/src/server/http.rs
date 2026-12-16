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

pub const MAX_HEADER_LINE: u64 = 8192;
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

/// Read one HTTP request from `stream` with bounded header lines and body size.
pub fn read_http_request(stream: &mut TcpStream) -> Result<Request, (u16, String)> {
    let cloned = stream.try_clone().map_err(|e| (500, e.to_string()))?;
    let mut reader = BufReader::new(cloned);
    read_http_request_from(&mut reader)
}

/// Read one HTTP request from any buffered reader (enables socket-free parser tests).
pub fn read_http_request_from<R: Read>(reader: &mut BufReader<R>) -> Result<Request, (u16, String)> {
    let first = cpt_client::files::read_line_at_most(reader, MAX_HEADER_LINE).map_err(|e| (400, e.to_string()))?.ok_or((400, "empty request".into()))?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or((400, "missing method".into()))?.to_owned();
    let target = parts.next().ok_or((400, "missing path".into()))?;
    let path = target.split('?').next().unwrap_or(target).to_owned();

    let mut headers = Vec::new();
    let mut content_len: Option<usize> = None;
    while let Some(line) = cpt_client::files::read_line_at_most(reader, MAX_HEADER_LINE).map_err(|e| (400, e.to_string()))? {
        if headers.len() >= 64 {
            return Err((400, "too many headers".into()));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_owned();
            let val = v.trim().to_owned();
            if key.eq_ignore_ascii_case("transfer-encoding") {
                return Err((400, "transfer-encoding is not supported".into()));
            }
            if key.eq_ignore_ascii_case("content-length") {
                if content_len.is_some() {
                    return Err((400, "duplicate content-length".into()));
                }
                content_len = Some(val.parse::<usize>().map_err(|_| (400, "invalid content-length".into()))?);
            }
            headers.push((key, val));
        }
    }

    let content_len = content_len.unwrap_or(0);

    let limit = match path.as_str() {
        "/api/lipsync-wav" => MAX_WAV_BODY,
        "/api/voice" => MAX_VOICE_BODY,
        _ => MAX_JSON_BODY,
    };
    if content_len > limit {
        return Err((413, format!("request body exceeds {limit} byte limit")));
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).map_err(|e| (400, format!("incomplete body: {e}")))?;
    }
    Ok(Request { method, path, headers, body })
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

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn check_loopback_origin(req: &Request, port: u16) -> Result<(), Response> {
    let allowed_127 = format!("127.0.0.1:{port}");
    let allowed_local = format!("localhost:{port}");
    match req.header("host") {
        Some(h) if h == allowed_127 || h == allowed_local => {}
        _ => return Err(err_json(403, "forbidden host")),
    }
    if let Some(origin) = req.header("origin") {
        let ok_127 = format!("http://127.0.0.1:{port}");
        let ok_local = format!("http://localhost:{port}");
        if origin != ok_127 && origin != ok_local {
            return Err(err_json(403, "forbidden origin"));
        }
    }
    if let Some(site) = req.header("sec-fetch-site") {
        if site != "same-origin" && site != "none" {
            return Err(err_json(403, "forbidden fetch site"));
        }
    }
    Ok(())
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
