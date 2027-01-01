"""Where cpt may send a secret: the host a client connects to, not how the URL begins.

Code: crates/cpt-core/src/endpoint.rs `may_carry_secret`, `api_base`, `on_this_machine` (re-exported, as `cpt_client::endpoint`); its users crates/cpt-adapter/src/builtin/api.rs `launch` (the chat API LLM's url), src/generation_api.rs `check_base`, src/channel.rs (an http channel's url), src/mcp_bridge.rs `may_carry_secret`, src/usage.rs `on_this_machine` (calls there are not priced), adapters/channel-slack/src/main.rs `api_base`, projects/connections/src/main.rs `endpoint`, projects/x402/src/offers.rs `url_ok`
Property: S (sound) a URL that may carry a secret, if the client reads it at all, goes over https or to a loopback host; M (machine) a URL said to be on this machine, if the client reads it at all, connects to a loopback host; A (api base) an API base URL may carry a secret and holds no credentials, query or fragment; L (local kept) http to localhost, 127.0.0.1 and [::1], with or without a port and path, is accepted
Result: holds for every URL built from the parts below (4 schemes x 10 credentials x 15 hosts x 5 ports x 10 tails = 30000 URLs). The prefix check it replaces (`starts_with("http://localhost")`, as the chat API LLM, http channels and pricing had it) gives counterexamples to S and M: "http://localhost.evil.example" and "http://localhost@evil.example"; ending the authority at "/" only and taking any character in it gives one to S: "http://evil.example#@localhost"

A URL is a pure value checked once where it is read (a label, a connection, an environment
variable); the model enumerates URLs rather than states. The reference reading is the one the
host's HTTP client applies (ureq on the `http` crate's `Uri`), written separately from the
implementation: the authority runs from "://" to the first "/", "?" or "#", the host follows
the last "@" in it, a bracketed host runs to its first "]", another to its first ":", and
the client refuses an authority with a character outside RFC 3986's set (it then connects
nowhere, so S and M hold for it trivially).

Limits: hosts are a fixed list of the shapes that matter (loopback names, names that start or
end like them, encodings of them, a public name); the reference does not resolve names, so
"127.1", "0x7f.0.0.1" and "localhost." count as not loopback (they are refused, which is safe;
L names the forms kept). IDNA is not modelled: non-ASCII is refused by the character check.
"""
import re
import sys
from itertools import product

SCHEMES = ["http", "https", "HTTP", "ftp"]
CREDS = ["", "u@", "localhost@", "localhost:80@", "u:p@", "a:b:c@", "[::1]@", "u@v@", "%40@", "x{y@"]
HOSTS = ["localhost", "LocalHost", "127.0.0.1", "[::1]", "evil.example", "localhost.evil.example", "127.0.0.1.evil",
         "localhost.", "127.1", "0x7f.0.0.1", "%6cocalhost", "[::1%25eth0]", "[::1", "evil.example\\@localhost", "evil.example#@localhost"]
PORTS = ["", ":80", ":", ":x", ":99999"]
TAILS = ["", "/v1", "/v1/", "?q=1", "#f", "/a@b", "?@evil.example", "#@evil.example", "/{m}|x", "/<x>"]
LOOPBACK = ["localhost", "127.0.0.1", "[::1]"]
# The client's characters in an authority (RFC 3986: unreserved, sub-delims, ":@[]%").
AUTHORITY_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~!$&'()*+,;=:@[]%")


def urls():
    for s, c, h, p, t in product(SCHEMES, CREDS, HOSTS, PORTS, TAILS):
        yield f"{s}://{c}{h}{p}{t}"


# The reference: where the HTTP client connects, or None where it refuses the URL.
def client(url):
    """(scheme lowercased, host lowercased) or None."""
    m = re.match(r"([A-Za-z][A-Za-z0-9+.-]*)://([^/?#]*)", url)
    if not m or any(ord(ch) <= 32 or ord(ch) >= 127 for ch in url):
        return None
    scheme, authority = m.group(1).lower(), m.group(2)
    if scheme not in ("http", "https") or not authority or not set(authority) <= AUTHORITY_CHARS:
        return None
    hostport = authority.split("@")[-1]
    if not hostport:
        return None
    if hostport[0] == "[":
        if "]" not in hostport:
            return None
        host = hostport[: hostport.index("]") + 1]
    else:
        host = hostport.split(":")[0]
    return scheme, host.lower()


# The implementation (crates/cpt-core/src/endpoint.rs), as written.
def origin(url, ends="/?#", charset=True):
    if not all(33 <= ord(ch) <= 126 and ch not in "\\<>" for ch in url):
        return None
    scheme, sep, rest = url.partition("://")
    if not sep:
        return None
    https = scheme.lower() == "https"
    if not https and scheme.lower() != "http":
        return None
    cut = min([i for i in (rest.find(c) for c in ends) if i >= 0], default=len(rest))
    authority = rest[:cut]
    if charset and not set(authority) <= AUTHORITY_CHARS:
        return None
    hostport = authority.rpartition("@")[2] if "@" in authority else authority
    if hostport.startswith("["):
        end = hostport[1:].find("]")
        if end < 0:
            return None
        host, port = hostport[: end + 2], hostport[end + 2 :]
    else:
        i = hostport.find(":")
        host, port = (hostport[:i], hostport[i:]) if i >= 0 else (hostport, "")
    if host in ("", "[]"):
        return None
    if port:
        if not port.startswith(":"):
            return None
        d = port[1:]
        if len(d) > 5 or not (d == "" or d.isdigit()) or (d and int(d) > 65535):
            return None
    return https, host


def on_this_machine(url):
    o = origin(url)
    return o is not None and o[1].lower() in LOOPBACK


def may_carry_secret(url):
    o = origin(url)
    return (o is not None and o[0]) or on_this_machine(url)


def api_base(url):
    rest = url.partition("://")[2]
    authority = rest[: rest.find("/")] if "/" in rest else rest
    return "?" not in url and "#" not in url and "@" not in authority and may_carry_secret(url)


# What it replaces.
def old_prefix(url):
    return url.startswith("https://") or url.startswith("http://localhost") or url.startswith("http://127.0.0.1")


def old_on_this_machine(url):
    return url.startswith("http://localhost") or url.startswith("http://127.0.0.1")


def slash_only_carry(url):
    o = origin(url, ends="/", charset=False)
    return o is not None and (o[0] or o[1].lower() in LOOPBACK)


def check(carry, machine, base):
    for url in urls():
        r = client(url)
        if carry(url) and r is not None:
            if not (r[0] == "https" or (r[0] == "http" and r[1] in LOOPBACK)):
                return f"S: {url!r} may carry a secret but connects to {r}"
        if machine(url) and r is not None:
            if r[1] not in LOOPBACK:
                return f"M: {url!r} is said to be on this machine but connects to {r}"
        if base(url):
            rest = url.partition("://")[2]
            authority = re.split(r"[/?#]", rest)[0]
            if not carry(url) or "?" in url or "#" in url or "@" in authority:
                return f"A: {url!r} is an API base"
    for host in LOOPBACK:
        for port, tail in product(["", ":8080", ":"], ["", "/v1", "/v1/{m}"]):
            url = f"http://{host}{port}{tail}"
            if not (carry(url) and base(url) and machine(url)):
                return f"L: {url!r} is refused"
    return None


def main():
    failed = False
    got = check(may_carry_secret, on_this_machine, api_base)
    n = sum(1 for _ in urls())
    print("ok   endpoint:" if got is None else "FAIL endpoint:", got or f"S, M, A, L hold for {n} URLs")
    failed |= got is not None
    for name, carry, machine in [
        ("prefix check", old_prefix, on_this_machine),
        ("prefix pricing", may_carry_secret, old_on_this_machine),
        ("authority ending at / only, any character in it", slash_only_carry, on_this_machine),
    ]:
        got = check(carry, machine, lambda u, carry=carry: carry(u) and "?" not in u and "#" not in u and "@" not in u)
        print(f"ok   mutation {name}: counterexample {got}" if got else f"FAIL mutation {name}: no counterexample")
        failed |= got is None
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
