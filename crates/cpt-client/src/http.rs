//! The HTTP of a page a program serves to its own person on this machine (cpt-console,
//! cpt-companion): one reader of a request and one decision on who may be answered.
//!
//! It is not a web server. It listens on the loopback address only, reads one request per
//! connection, and bounds every part of it. A request is read in two steps, its head with
//! [`read_head`] and its body with [`read_body`], so that the program decides between them
//! who is let in ([`local_page`], its key with [`crate::same_bytes`]): who is not let in
//! makes the program hold no body in memory.

use std::io::{self, BufRead, Read};
use std::net::TcpListener;

/// The longest request line or header line, in bytes.
pub const MAX_HEADER_LINE: u64 = 8192;
/// The most header lines of one request.
pub const MAX_HEADERS: usize = 64;

/// Why a request is not answered: the HTTP status and the words.
pub type Refusal = (u16, String);

/// A request before its body: what [`read_head`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub method: String,
    /// The target as it was sent: the path, then `?` and the query when there is one.
    pub target: String,
    pub headers: Vec<(String, String)>,
    /// The length the request gives its body (0 when it gives none).
    pub content_length: usize,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The target before `?`, as it was sent (not decoded).
    pub fn path(&self) -> &str {
        self.target.split_once('?').map_or(self.target.as_str(), |(p, _)| p)
    }

    /// The target after `?` (empty when there is none), as it was sent.
    pub fn query(&self) -> &str {
        self.target.split_once('?').map_or("", |(_, q)| q)
    }
}

/// The first header `name` (any case) among `headers`.
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// A listener on this machine's loopback address, and no other: a page for the person at
/// this machine is not offered to the network.
pub fn listen(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", port))
}

fn bad(why: impl Into<String>) -> Refusal {
    (400, why.into())
}

/// Read a request's line and headers. A line longer than [`MAX_HEADER_LINE`], more than
/// [`MAX_HEADERS`] headers, a `Transfer-Encoding`, or a `Content-Length` given twice or not
/// as a number is refused (400): a body whose end two readers could place differently is
/// not read.
pub fn read_head(r: &mut impl BufRead) -> Result<Head, Refusal> {
    fn line(r: &mut impl BufRead) -> Result<Option<String>, Refusal> {
        crate::files::read_line_at_most(r, MAX_HEADER_LINE).map_err(|e| bad(e.to_string()))
    }
    let first = line(r)?.ok_or_else(|| bad("empty request"))?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or_else(|| bad("the request has no method"))?.to_owned();
    let target = parts.next().ok_or_else(|| bad("the request has no target"))?.to_owned();
    let mut headers = Vec::new();
    let mut length: Option<usize> = None;
    while let Some(h) = line(r)? {
        if h.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(bad("too many headers"));
        }
        let Some((k, v)) = h.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k.eq_ignore_ascii_case("transfer-encoding") {
            return Err(bad("transfer-encoding is not supported"));
        }
        if k.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return Err(bad("content-length is given twice"));
            }
            // Digits only: `+2` is a number to Rust and not to HTTP.
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad("content-length is not a number"));
            }
            length = Some(v.parse().map_err(|_| bad("content-length is not a number"))?);
        }
        headers.push((k.to_owned(), v.to_owned()));
    }
    Ok(Head { method, target, headers, content_length: length.unwrap_or(0) })
}

/// Read the body `head` announces, of at most `limit` bytes: a longer one is refused (413)
/// before any of it is read or given room.
pub fn read_body(r: &mut impl Read, head: &Head, limit: usize) -> Result<Vec<u8>, Refusal> {
    if head.content_length > limit {
        return Err((413, format!("the request body exceeds the limit of {limit} bytes")));
    }
    let mut body = vec![0; head.content_length];
    r.read_exact(&mut body).map_err(|e| bad(format!("incomplete body: {e}")))?;
    Ok(body)
}

/// What about a request says it is not this page's own (see [`local_page`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotLocal {
    /// `Host` is not this machine's loopback name with the page's port (another name that
    /// resolves here is how another site reaches a local page).
    Host,
    /// `Origin` is given and is not the page's.
    Origin,
    /// `Sec-Fetch-Site` is given and is neither `same-origin` (the page's own requests) nor
    /// `none` (an address a person opened): a page of another port or name of this machine
    /// is another site.
    Site,
}

/// Whether a request with these headers is the page's own: sent to `127.0.0.1:<port>` or
/// `localhost:<port>`, and from no other site. The one decision for every page a program
/// serves; the program's key is checked apart (with [`crate::same_bytes`]).
pub fn local_page(headers: &[(String, String)], port: u16) -> Result<(), NotLocal> {
    let names = ["127.0.0.1", "localhost"];
    let host = header(headers, "host").unwrap_or_default();
    if !names.iter().any(|n| host == format!("{n}:{port}")) {
        return Err(NotLocal::Host);
    }
    if let Some(origin) = header(headers, "origin") {
        if !names.iter().any(|n| origin == format!("http://{n}:{port}")) {
            return Err(NotLocal::Origin);
        }
    }
    if header(headers, "sec-fetch-site").is_some_and(|s| s != "same-origin" && s != "none") {
        return Err(NotLocal::Site);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    fn head(text: &str) -> Result<Head, Refusal> {
        read_head(&mut BufReader::new(text.as_bytes()))
    }

    #[test]
    fn a_head_is_read_and_its_parts_are_bounded() {
        let h = head("POST /api/do?x=1 HTTP/1.1\r\nHost: 127.0.0.1:4000\r\ncontent-length: 2\r\n\r\n{}").unwrap();
        assert_eq!((h.method.as_str(), h.path(), h.query(), h.content_length), ("POST", "/api/do", "x=1", 2));
        assert_eq!(h.header("HOST"), Some("127.0.0.1:4000"));
        assert_eq!(head("").unwrap_err().0, 400);
        assert_eq!(head("GET\r\n\r\n").unwrap_err().0, 400);
        // A line and a count of headers past the bounds.
        assert_eq!(head(&format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(9000))).unwrap_err().0, 400);
        let many = format!("GET / HTTP/1.1\r\n{}\r\n", "X: y\r\n".repeat(MAX_HEADERS + 1));
        assert_eq!(head(&many).unwrap_err(), (400, "too many headers".to_owned()));
        assert!(head(&format!("GET / HTTP/1.1\r\n{}\r\n", "X: y\r\n".repeat(MAX_HEADERS))).is_ok());
    }

    #[test]
    fn a_body_whose_end_is_not_plain_is_refused() {
        for extra in ["Transfer-Encoding: chunked", "Content-Length: 2\r\nContent-Length: 2", "Content-Length: two", "Content-Length: +2", "Content-Length:"] {
            let e = head(&format!("POST / HTTP/1.1\r\n{extra}\r\n\r\n{{}}")).unwrap_err();
            assert_eq!(e.0, 400, "{extra}: {e:?}");
        }
    }

    #[test]
    fn a_body_past_the_limit_is_given_no_room() {
        let text = "POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc";
        let mut r = BufReader::new(text.as_bytes());
        let h = read_head(&mut r).unwrap();
        assert_eq!(read_body(&mut r, &h, 3).unwrap(), b"abc");
        let mut r = BufReader::new("POST / HTTP/1.1\r\nContent-Length: 4294967296\r\n\r\n".as_bytes());
        let h = read_head(&mut r).unwrap();
        assert_eq!(read_body(&mut r, &h, 1 << 20).unwrap_err().0, 413);
        // Shorter than it says.
        let mut r = BufReader::new("POST / HTTP/1.1\r\nContent-Length: 4\r\n\r\nab".as_bytes());
        let h = read_head(&mut r).unwrap();
        assert_eq!(read_body(&mut r, &h, 8).unwrap_err().0, 400);
    }

    #[test]
    fn only_the_pages_own_requests_are_local() {
        let with = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        for host in ["127.0.0.1:4000", "localhost:4000"] {
            assert_eq!(local_page(&with(&[("Host", host)]), 4000), Ok(()));
        }
        for host in ["", "127.0.0.1", "127.0.0.1:4001", "127.0.0.1:04000", "evil.example:4000", "127.0.0.1.evil.example:4000", "[::1]:4000"] {
            assert_eq!(local_page(&with(&[("Host", host)]), 4000), Err(NotLocal::Host), "{host}");
        }
        assert_eq!(local_page(&[], 4000), Err(NotLocal::Host));
        let host = ("Host", "127.0.0.1:4000");
        assert_eq!(local_page(&with(&[host, ("Origin", "http://localhost:4000")]), 4000), Ok(()));
        for origin in ["http://127.0.0.1:4001", "https://127.0.0.1:4000", "http://evil.example", "null"] {
            assert_eq!(local_page(&with(&[host, ("Origin", origin)]), 4000), Err(NotLocal::Origin), "{origin}");
        }
        for site in ["same-origin", "none"] {
            assert_eq!(local_page(&with(&[host, ("Sec-Fetch-Site", site)]), 4000), Ok(()));
        }
        for site in ["cross-site", "same-site", ""] {
            assert_eq!(local_page(&with(&[host, ("sec-fetch-site", site)]), 4000), Err(NotLocal::Site), "{site}");
        }
    }
}
