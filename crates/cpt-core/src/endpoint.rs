//! The one check of where cpt may send a secret (a key, a token): HTTPS anywhere, or HTTP only
//! to this machine (`localhost`, `127.0.0.1`, `[::1]`).
//!
//! The chat API LLM (`builtin::api`), image and video generation, http channels, MCP servers
//! and the pricing of calls to this machine in the host, and the channel programs (Slack, webhook; through
//! `cpt_client::endpoint`, re-exported by the client) all decide with these functions, so a
//! URL one of them refuses the others refuse too. The host is read whole, as a client connects
//! to it (the `http` crate's `Uri`, which ureq uses): `http://localhost.example` and
//! `http://localhost@example` are not this machine.
//!
//! No input limit is set here: the check reads the URL once, left to right, and allocates
//! nothing; where a URL comes from (a label, a connection, an environment variable) bounds it.

/// Why an API base URL is refused, said the same way wherever it is checked.
pub const REFUSED: &str = "use HTTPS, or HTTP to this machine (localhost, 127.0.0.1 or [::1]), without credentials, query or fragment";

/// The hosts that are this machine.
const LOOPBACK: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

/// The scheme (`true` for https) and the host a client connects to for `url`, with its port
/// checked; `None` if `url` is not one plain http(s) URL.
fn origin(url: &str) -> Option<(bool, &str)> {
    // No spaces, controls or non-ASCII anywhere; no backslash (some clients read it as a slash,
    // ending the host there, others as a character) and no `<`, `>` (no client takes them).
    // Other characters a URI should escape (`{`, `|`, `^`, ...) are left to the client outside
    // the host: they cannot move it, and a webhook's or a filled-in token's query may hold them.
    if !url.bytes().all(|b| b.is_ascii_graphic() && !b"\\<>".contains(&b)) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let https = scheme.eq_ignore_ascii_case("https");
    if !https && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    // The authority holds RFC 3986's characters only (unreserved, sub-delims, `:@[]%`).
    if !authority.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@[]%".contains(&b)) {
        return None;
    }
    // Credentials come before the last `@`; the host is what follows it.
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = match hostport.strip_prefix('[') {
        Some(v6) => {
            let end = v6.find(']')?;
            (&hostport[..end + 2], &v6[end + 1..])
        }
        None => match hostport.find(':') {
            Some(i) => (&hostport[..i], &hostport[i..]),
            None => (hostport, ""),
        },
    };
    if host.is_empty() || host == "[]" {
        return None;
    }
    // A port is digits up to 65535; an empty one (`host:`) is the scheme's own, as RFC 3986
    // and the client read it.
    if !port.is_empty() {
        let digits = port.strip_prefix(':')?;
        if digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) || digits.parse::<u32>().is_ok_and(|p| p > 65535) {
            return None;
        }
    }
    Some((https, host))
}

/// Whether `url` goes to this machine: its host, read whole, is `localhost`, `127.0.0.1` or
/// `[::1]` (calls there are not priced).
pub fn on_this_machine(url: &str) -> bool {
    origin(url).is_some_and(|(_, host)| LOOPBACK.iter().any(|l| host.eq_ignore_ascii_case(l)))
}

/// Whether a secret may go to `url`: HTTPS, or HTTP to this machine.
pub fn may_carry_secret(url: &str) -> bool {
    origin(url).is_some_and(|(https, _)| https) || on_this_machine(url)
}

/// Accept `url` as an API base URL, or say why not ([`REFUSED`]): it may carry a secret, and
/// holds no credentials, query or fragment (cpt adds paths to it).
pub fn api_base(url: &str) -> Result<(), &'static str> {
    let authority = url.split_once("://").map_or("", |(_, r)| &r[..r.find('/').unwrap_or(r.len())]);
    if url.contains(['?', '#']) || authority.contains('@') || !may_carry_secret(url) {
        return Err(REFUSED);
    }
    Ok(())
}

/// The host of `url` when it is a link a person can be sent to as it reads: HTTPS on its usual
/// port, without credentials. What it is compared with is the caller's.
pub fn https_host(url: &str) -> Option<&str> {
    let (https, host) = origin(url)?;
    let rest = url.split_once("://")?.1;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    // What follows the host: nothing, or the usual port. Credentials come before it.
    (https && matches!(authority.strip_prefix(host)?, "" | ":" | ":443")).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_anywhere_and_http_to_this_machine_are_accepted() {
        for url in [
            "https://api.openai.com/v1",
            "https://api.anthropic.com",
            "HTTPS://example.com:8443/v1/",
            "http://localhost:11434/v1",
            "http://LOCALHOST/v1",
            "http://127.0.0.1:8080",
            "http://[::1]:8080/v1",
            "https://[2001:db8::1]/v1",
            "https://example.com:/v1",
            "https://example.com/v1/{model}|x^y",
        ] {
            assert_eq!(api_base(url), Ok(()), "{url}");
        }
    }

    #[test]
    fn a_name_that_only_starts_like_this_machine_is_refused() {
        for url in [
            "http://localhost.evil.example/v1",
            "http://localhost@evil.example/v1",
            "http://localhost:80@evil.example",
            "http://127.0.0.1.evil.example/v1",
            "http://127.0.0.1@evil.example",
            "http://localhostevil.example",
            "http://[::1].evil.example",
            "http://example.com/v1",
            "http://[::2]/v1",
        ] {
            assert_eq!(api_base(url), Err(REFUSED), "{url}");
        }
    }

    #[test]
    fn credentials_query_fragment_and_malformed_urls_are_refused() {
        for url in [
            "",
            "/v1",
            "api.openai.com/v1",
            "ftp://example.com",
            "https://",
            "https:///v1",
            "https://u:p@example.com/v1",
            "https://example.com/v1?x=1",
            "https://example.com/v1#f",
            "https://example.com/a\\b",
            "https://exa mple.com",
            "https://example.com/\n",
            "https://ex\u{e4}mple.com",
            "https://example.com:http",
            "https://example.com/<v1>",
            "https://ex{a}mple.com/v1",
            "https://exa|mple.com/v1",
            "https://example.com:99999",
            "https://[::1/v1",
            "https://[]/v1",
            "https://[::1]x/v1",
        ] {
            assert_eq!(api_base(url), Err(REFUSED), "{url:?}");
        }
    }

    #[test]
    fn only_the_exact_loopback_names_are_this_machine() {
        // The host a client connects to, however the rest of the URL tries to move it: after
        // the last `@`, before `/`, `?` or `#`, and never re-read (no percent-decoding, no
        // shorthand IPv4, no trailing dot).
        for url in [
            "http://evil.example#@localhost/",
            "http://evil.example?@localhost/",
            "http://evil.example/@localhost/",
            "http://evil.example\\@localhost/",
            "http://[::1]@evil.example/",
            "http://localhost:x@evil.example/",
            "http://a:b:c@evil.example/",
            "http://%6cocalhost/",
            "http://localhost%2eevil.example/",
            "http://[::1%25eth0]/",
            "http://localhost./",
            "http://127.1/",
            "http://0x7f.0.0.1/",
            "http://2130706433/",
            "http://localhost\t/",
        ] {
            assert!(!on_this_machine(url), "{url}");
            assert!(!may_carry_secret(url), "{url}");
        }
        for url in [
            "http://a:b@localhost/",
            "http://a@b@localhost:8080/",
            "http://localhost:/v1",
            "http://localhost#@evil.example",
            "http://localhost/?u=@evil.example",
        ] {
            assert!(on_this_machine(url), "{url}");
            assert!(may_carry_secret(url), "{url}");
        }
    }

    #[test]
    fn a_secret_goes_where_the_client_connects_not_where_the_name_starts() {
        for url in [
            "https://hooks.example/x?token=1",
            "https://hooks.example/x?token=1|abc^d",
            "https://u:p@example.com/v1",
            "http://u@localhost:8080/v1",
            "http://[::1]/mcp#f",
        ] {
            assert!(may_carry_secret(url), "{url}");
        }
        for url in [
            "http://localhost@evil.example",
            "http://localhost:80@evil.example/",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "http://::1/",
            "",
            "localhost",
        ] {
            assert!(!may_carry_secret(url), "{url}");
            assert!(!on_this_machine(url), "{url}");
        }
        for url in ["http://localhost:11434/v1", "http://127.0.0.1/v1", "https://[::1]:8443", "http://u@localhost/"] {
            assert!(on_this_machine(url), "{url}");
        }
        assert!(!on_this_machine("https://api.openai.com/v1"));
    }

    #[test]
    fn a_link_names_its_host_only_when_it_is_plain_https() {
        for url in ["https://a.example/x?y#z", "https://a.example", "https://a.example:443/x", "https://a.example:/x"] {
            assert_eq!(https_host(url), Some("a.example"), "{url}");
        }
        for url in [
            "http://a.example/",
            "https://b.example@a.example/",
            "https://a.example@b.example/",
            "https://a@a/",
            "https://a.example:8443/",
            "https://b.example\\.a.example/",
            "https://a.example/x y",
            "file:///etc/passwd",
            "-a",
            "",
        ] {
            assert_eq!(https_host(url), None, "{url}");
        }
    }
}
