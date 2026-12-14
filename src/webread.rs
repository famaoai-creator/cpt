//! Fetching a document URL for `cpt read`: public addresses only, every redirect hop
//! checked again, a pinned resolver so the connection goes to the addresses that were
//! checked, and a byte limit. The fetch itself is permitted (or not) by the caller —
//! this module only makes the connection safe to make.

use std::net::ToSocketAddrs;
use std::time::Duration;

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

/// One GET against addresses checked to be public. Redirects come back for the caller
/// to re-check: a redirect is never followed to an unchecked host.
fn one_get(url: &str) -> Result<(u16, Option<String>, String, Vec<u8>), String> {
    let (host, port) = host_port(url)?;
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    if addrs.is_empty() || addrs.iter().any(|s| crate::egress::internal(s.ip())) {
        return Err(format!("{host} is on this machine or a private network; URL reading reaches public addresses only"));
    }
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).max_redirects(0).http_status_as_error(false).build();
    let http = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), crate::egress::Pinned(addrs));
    let mut resp = http.get(url).header("user-agent", "cpt-document-reader").call().map_err(|e| format!("{url}: {e}"))?;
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

fn absolutize(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let authority_end = base[scheme_end..].find('/').map(|i| scheme_end + i).unwrap_or(base.len());
    if let Some(rest) = location.strip_prefix("//") {
        return format!("{}:{}", &base[..scheme_end - 3], rest);
    }
    if location.starts_with('/') {
        return format!("{}{}", &base[..authority_end], location);
    }
    let dir = base[..base.len().max(authority_end)].rsplit_once('/').map(|(d, _)| d).unwrap_or(base);
    format!("{dir}/{location}")
}

/// Fetch `url` for reading, following up to five redirects — each re-checked against
/// the public-address rule before it is connected to.
pub fn fetch(url: &str) -> Result<Fetched, String> {
    let mut current = url.to_string();
    let mut redirects = Vec::new();
    for _ in 0..=MAX_REDIRECTS {
        let (status, location, content_type, bytes) = one_get(&current)?;
        if let Some(to) = location {
            if to.is_empty() {
                return Err(format!("{current}: redirect without a location"));
            }
            let next = absolutize(&current, &to);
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
    use super::absolutize;

    #[test]
    fn redirects_resolve_against_the_current_url() {
        let base = "https://example.org/a/b?q=1";
        assert_eq!(absolutize(base, "https://other.example/x"), "https://other.example/x");
        assert_eq!(absolutize(base, "http://other.example/x"), "http://other.example/x");
        assert_eq!(absolutize(base, "/root"), "https://example.org/root");
        assert_eq!(absolutize("https://example.org:8443/a/b", "/root?x"), "https://example.org:8443/root?x");
        assert_eq!(absolutize("https://example.org/a/b", "c"), "https://example.org/a/c");
        assert_eq!(absolutize("https://example.org/a/b/", "c"), "https://example.org/a/b/c");
        assert_eq!(absolutize("https://example.org/a/b", "../c"), "https://example.org/a/../c");
    }

    /// What the joining does today where it departs from RFC 3986. A redirect target is
    /// re-checked against the public-address rule before it is fetched, so these change
    /// where a read goes, never whether an unchecked host is reached.
    #[test]
    fn current_departures_from_rfc_3986_are_pinned() {
        // A scheme-relative location loses its `//`; the next fetch refuses the result.
        assert_eq!(absolutize("https://example.org/a/b?q=1", "//cdn.example/x"), "https:cdn.example/x");
        assert_eq!(absolutize("http://example.org/a", "//cdn.example/x"), "http:cdn.example/x");
        assert!(super::host_port("https:cdn.example/x").is_err());
        // A relative location on a URL without a path replaces the host.
        assert_eq!(absolutize("https://example.org", "c"), "https://c");
        // A query or fragment location drops the last path segment.
        assert_eq!(absolutize("https://example.org/a/b", "?x"), "https://example.org/a/?x");
        // A `/` in the current query is taken as a path separator.
        assert_eq!(absolutize("https://example.org/a?next=/b/c", "d"), "https://example.org/a?next=/b/d");
        // Only lowercase schemes are absolute.
        assert_eq!(absolutize("https://example.org/a/b", "HTTPS://x/y"), "https://example.org/a/HTTPS://x/y");
    }
}
