//! Fetching a public URL, for `cpt read` and the agent's WebFetch: public addresses only, a
//! pinned resolver so the connection goes to the addresses that were checked, and a byte
//! limit. `cpt read` follows redirects, each hop checked again. The fetch itself is permitted
//! (or not) by the caller — this module only makes the connection safe to make.

use std::net::ToSocketAddrs;
use std::time::Duration;

/// An HTTP answer's body as text, when it is at most `limit` bytes: ureq refuses a longer
/// one (an error, never a cut). Every answer the core reads whole as text goes through here,
/// so the limit is never left out.
pub(crate) fn body_text(body: &mut ureq::Body, limit: u64) -> Result<String, ureq::Error> {
    body.with_config().limit(limit).read_to_string()
}

/// A fetched document: the body and where it actually came from.
#[derive(Debug)]
pub struct Fetched {
    pub url: String,
    pub final_url: String,
    pub status: u16,
    pub content_type: String,
    pub redirects: Vec<String>,
    pub bytes: Vec<u8>,
}

/// Largest document a URL read brings in.
pub const MAX_URL_BYTES: usize = 32 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// The host and port of an http(s) URL, or why it is not one.
fn host_port(url: &str) -> Result<(String, u16), String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).ok_or("only http and https URLs can be read")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err("the URL has no host".into());
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = match host_port.strip_prefix('[') {
        Some(v6) => {
            let (h, p) = v6.split_once(']').ok_or("bad IPv6 address in URL")?;
            (h.to_owned(), p.strip_prefix(':').and_then(|p| p.parse().ok()))
        }
        None => match host_port.rsplit_once(':') {
            Some((h, p)) => (h.to_owned(), p.parse().ok()),
            None => (host_port.to_owned(), None),
        },
    };
    if host.is_empty() {
        return Err("the URL has no host".into());
    }
    Ok((host, port.unwrap_or(if url.starts_with("https") { 443 } else { 80 })))
}

/// One GET against addresses checked to be public. The connection goes to those addresses,
/// not to what a second lookup returns (a host that answers with a public address, then a
/// private one). Redirects come back for the caller to re-check: a redirect is never
/// followed to an unchecked host. `what` is asking, as the refusal names it.
pub(crate) fn get_public(url: &str, user_agent: &str, what: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
    let (host, port) = host_port(url)?;
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    if addrs.is_empty() || addrs.iter().any(|s| crate::egress::internal(s.ip())) {
        return Err(format!("{host} is on this machine or a private network; {what} reaches public addresses only"));
    }
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).max_redirects(0).http_status_as_error(false).build();
    let http = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), crate::egress::Pinned(addrs));
    http.get(url).header("user-agent", user_agent).call().map_err(|e| format!("{url}: {e}"))
}

fn one_get(url: &str) -> Result<(u16, Option<String>, String, Vec<u8>), String> {
    let mut resp = get_public(url, "cpt-document-reader", "URL reading")?;
    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        let to = resp.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        return Ok((status, Some(to), String::new(), Vec::new()));
    }
    let content_type =
        resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let bytes = resp.body_mut().with_config().limit((MAX_URL_BYTES + 1) as u64).read_to_vec().map_err(|e| format!("{url}: {e}"))?;
    Ok((status, None, content_type, bytes))
}

/// A URI reference split as RFC 3986 Appendix B splits it.
struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: &'a str,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

fn parts(s: &str) -> Parts<'_> {
    let (s, fragment) = s.split_once('#').map_or((s, None), |(a, f)| (a, Some(f)));
    let (s, query) = s.split_once('?').map_or((s, None), |(a, q)| (a, Some(q)));
    // A scheme is what comes before the first ':', when no '/' comes before it.
    let (scheme, s) = match s.find([':', '/']) {
        Some(i) if i > 0 && s.as_bytes()[i] == b':' => (Some(&s[..i]), &s[i + 1..]),
        _ => (None, s),
    };
    let (authority, path) = match s.strip_prefix("//") {
        Some(rest) => {
            let end = rest.find('/').unwrap_or(rest.len());
            (Some(&rest[..end]), &rest[end..])
        }
        None => (None, s),
    };
    Parts { scheme, authority, path, query, fragment }
}

/// RFC 3986 5.2.4.
fn remove_dot_segments(path: &str) -> String {
    let mut input = path;
    let mut out = String::with_capacity(path.len());
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../").or_else(|| input.strip_prefix("./")) {
            input = rest;
        } else if input.starts_with("/./") {
            input = &input[2..];
        } else if input == "/." {
            input = "/";
        } else if input.starts_with("/../") || input == "/.." {
            input = if input == "/.." { "/" } else { &input[3..] };
            out.truncate(out.rfind('/').unwrap_or(0));
        } else if input == "." || input == ".." {
            input = "";
        } else {
            // The first segment, with its leading '/' if any, up to the next '/'.
            let first = input.chars().next().map_or(0, char::len_utf8);
            let end = input[first..].find('/').map_or(input.len(), |i| i + first);
            out.push_str(&input[..end]);
            input = &input[end..];
        }
    }
    out
}

/// Where a redirect's `location` points from `base` (RFC 3986 5.2.2, strict; the scheme
/// kept lowercase, as 6.2.2.1 allows). The result is not checked here: the next fetch
/// takes only an http(s) URL to a public address.
fn absolutize(base: &str, location: &str) -> String {
    let (b, r) = (parts(base), parts(location));
    let (scheme, authority, path, query);
    if r.scheme.is_some() {
        (scheme, authority, path, query) = (r.scheme, r.authority, remove_dot_segments(r.path), r.query);
    } else if r.authority.is_some() {
        (scheme, authority, path, query) = (b.scheme, r.authority, remove_dot_segments(r.path), r.query);
    } else if r.path.is_empty() {
        (scheme, authority, path, query) = (b.scheme, b.authority, b.path.to_owned(), r.query.or(b.query));
    } else if r.path.starts_with('/') {
        (scheme, authority, path, query) = (b.scheme, b.authority, remove_dot_segments(r.path), r.query);
    } else {
        // 5.2.3 merge.
        let merged = if b.authority.is_some() && b.path.is_empty() {
            format!("/{}", r.path)
        } else {
            format!("{}{}", b.path.rfind('/').map_or("", |i| &b.path[..=i]), r.path)
        };
        (scheme, authority, path, query) = (b.scheme, b.authority, remove_dot_segments(&merged), r.query);
    }
    // 5.3 recomposition.
    let mut out = String::new();
    if let Some(s) = scheme {
        out.push_str(&s.to_ascii_lowercase());
        out.push(':');
    }
    if let Some(a) = authority {
        out.push_str("//");
        out.push_str(a);
    }
    out.push_str(&path);
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    if let Some(f) = r.fragment {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// Where a redirect from `current` to `location` goes. A redirect from https to plain http
/// is refused: what was asked over TLS is not read in the clear.
fn next_hop(current: &str, location: &str) -> Result<String, String> {
    if location.is_empty() {
        return Err(format!("{current}: redirect without a location"));
    }
    let next = absolutize(current, location);
    if current.starts_with("https://") && next.starts_with("http://") {
        return Err(format!("{current}: redirects from https to plain http ({next}); cpt does not follow it. Read the http URL itself if it is meant"));
    }
    Ok(next)
}

/// Fetch `url` for reading, following up to five redirects — each re-checked against
/// the public-address rule before it is connected to.
pub fn fetch(url: &str) -> Result<Fetched, String> {
    let mut current = url.to_string();
    let mut redirects = Vec::new();
    for _ in 0..=MAX_REDIRECTS {
        let (status, location, content_type, bytes) = one_get(&current)?;
        if let Some(to) = location {
            let next = next_hop(&current, &to)?;
            redirects.push(current.clone());
            current = next;
            continue;
        }
        if status >= 400 {
            return Err(format!("{current}: server answered {status}"));
        }
        if bytes.len() > MAX_URL_BYTES {
            return Err(format!("{current}: document exceeds 32 MiB"));
        }
        return Ok(Fetched { url: url.to_string(), final_url: current, status, content_type, redirects, bytes });
    }
    Err(format!("{url}: more than {MAX_REDIRECTS} redirects"))
}

/// Select the reader using the final response, after redirects.
pub fn extension_for(fetched: &Fetched) -> Option<String> {
    cpt_document::url_extension(&fetched.content_type, &fetched.final_url, &fetched.bytes)
}

#[cfg(test)]
mod tests {
    use super::{absolutize, next_hop};

    #[test]
    fn a_redirect_from_https_to_http_is_refused() {
        let e = next_hop("https://example.org/a", "http://example.org/b").unwrap_err();
        assert!(e.contains("from https to plain http") && e.contains("http://example.org/b"), "{e}");
        assert!(next_hop("https://example.org/a", "HTTP://example.org/b").is_err(), "whatever the case of its scheme");
        assert_eq!(next_hop("https://example.org/a", "//cdn.example/b").unwrap(), "https://cdn.example/b");
        assert_eq!(next_hop("http://example.org/a", "https://example.org/b").unwrap(), "https://example.org/b");
        assert_eq!(next_hop("http://example.org/a", "//cdn.example/b").unwrap(), "http://cdn.example/b");
        assert!(next_hop("https://example.org/a", "").unwrap_err().contains("without a location"));
    }

    /// RFC 3986 5.4: every example, normal and abnormal, from its http base.
    #[test]
    fn redirects_resolve_as_rfc_3986_resolves_its_examples() {
        let base = "http://a/b/c/d;p?q";
        let normal = [
            ("g:h", "g:h"),
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("g#s", "http://a/b/c/g#s"),
            ("g?y#s", "http://a/b/c/g?y#s"),
            (";x", "http://a/b/c/;x"),
            ("g;x", "http://a/b/c/g;x"),
            ("g;x?y#s", "http://a/b/c/g;x?y#s"),
            ("", "http://a/b/c/d;p?q"),
            (".", "http://a/b/c/"),
            ("./", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../", "http://a/b/"),
            ("../g", "http://a/b/g"),
            ("../..", "http://a/"),
            ("../../", "http://a/"),
            ("../../g", "http://a/g"),
        ];
        let abnormal = [
            ("../../../g", "http://a/g"),
            ("../../../../g", "http://a/g"),
            ("/./g", "http://a/g"),
            ("/../g", "http://a/g"),
            ("g.", "http://a/b/c/g."),
            (".g", "http://a/b/c/.g"),
            ("g..", "http://a/b/c/g.."),
            ("..g", "http://a/b/c/..g"),
            ("./../g", "http://a/b/g"),
            ("./g/.", "http://a/b/c/g/"),
            ("g/./h", "http://a/b/c/g/h"),
            ("g/../h", "http://a/b/c/h"),
            ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
            ("g;x=1/../y", "http://a/b/c/y"),
            ("g?y/./x", "http://a/b/c/g?y/./x"),
            ("g?y/../x", "http://a/b/c/g?y/../x"),
            ("g#s/./x", "http://a/b/c/g#s/./x"),
            ("g#s/../x", "http://a/b/c/g#s/../x"),
            // Strict: a reference with the base's scheme is not relative.
            ("http:g", "http:g"),
        ];
        for (r, want) in normal.iter().chain(&abnormal) {
            assert_eq!(absolutize(base, r), *want, "{r:?}");
            // The same from an https base.
            let https = |u: &str| u.strip_prefix("http:").map_or(u.to_owned(), |rest| format!("https:{rest}"));
            assert_eq!(absolutize(&https(base), r), if *r == "http:g" { "http:g".to_owned() } else { https(want) }, "{r:?} from https");
        }
    }

    /// What the joining before RFC 3986 got wrong.
    #[test]
    fn redirects_that_were_joined_wrongly_are_joined_as_rfc_3986_says() {
        // A scheme-relative location keeps its `//`, and so reaches the CDN.
        assert_eq!(absolutize("https://example.org/a/b?q=1", "//cdn.example/x"), "https://cdn.example/x");
        assert!(super::host_port(&absolutize("https://example.org/a", "//cdn.example/x")).is_ok());
        // A relative location on a URL without a path keeps the host.
        assert_eq!(absolutize("https://example.org", "c"), "https://example.org/c");
        // A query location keeps the last path segment.
        assert_eq!(absolutize("https://example.org/a/b", "?x"), "https://example.org/a/b?x");
        // A `/` in the current query is not a path separator.
        assert_eq!(absolutize("https://example.org/a?next=/b/c", "d"), "https://example.org/d");
        // A scheme in capitals is absolute, kept lowercase.
        assert_eq!(absolutize("https://example.org/a/b", "HTTPS://x/y"), "https://x/y");
        // The port and an absolute location stay as given.
        assert_eq!(absolutize("https://example.org:8443/a/b", "/root?x"), "https://example.org:8443/root?x");
        assert_eq!(absolutize("https://example.org/a/b", "http://other.example/x"), "http://other.example/x");
        // A path that is not ASCII is split by characters.
        assert_eq!(absolutize("https://example.org/é/b", "é/./c"), "https://example.org/é/é/c");
    }
}
