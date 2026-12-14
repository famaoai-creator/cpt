"""Where cpt may send a secret: the host a client connects to, not how the URL begins.

Code: crates/cpt-adapter/src/endpoint.rs `may_carry_secret`, `api_base`, `on_this_machine`; its users crates/cpt-adapter/src/builtin/api.rs `launch` (the chat API LLM's url), src/generation_api.rs `check_base`, src/channel.rs (an http channel's url), src/mcp_bridge.rs `may_carry_secret`, src/usage.rs `on_this_machine` (calls there are not priced), adapters/channel-slack/src/main.rs `api_base`
Property: S (sound) a URL that may carry a secret goes, as RFC 3986 reads it, over https or to a loopback host; M (machine) a URL said to be on this machine connects to a loopback host; A (api base) an API base URL may carry a secret and holds no credentials, query or fragment; L (local kept) http to localhost, 127.0.0.1 and [::1], with or without a port and path, is accepted
Result: holds for every URL built from the parts below (4 schemes x 5 credentials x 7 hosts x 5 ports x 6 tails = 4200 URLs). The prefix check it replaces (`starts_with("http://localhost")`, as the chat API LLM, http channels and pricing had it) gives counterexamples to S and M: "http://localhost.evil.example" and "http://localhost@evil.example"

A URL is a pure value checked once where it is read (a label, a connection, an environment
variable); the model enumerates URLs rather than states. The reference reading is RFC 3986's
as an HTTP client applies it: the authority runs from "://" to the first "/", "?" or "#", the
host follows the last "@" in it, and a port follows the host's last ":" (after "]" for IPv6).

Limits: hosts are a fixed list of the shapes that matter (loopback names, names that start
like them, a public name); percent-encoding and IDNA are not modelled, both are refused by the
character check (a "%" host is not a loopback name, non-ASCII is refused).
"""
import sys
from itertools import product

SCHEMES = ["http", "https", "HTTP", "ftp"]
CREDS = ["", "u@", "localhost@", "localhost:80@", "u:p@"]
HOSTS = ["localhost", "LocalHost", "127.0.0.1", "[::1]", "evil.example", "localhost.evil.example", "127.0.0.1.evil"]
PORTS = ["", ":80", ":", ":x", ":99999"]
TAILS = ["", "/v1", "/v1/", "?q=1", "#f", "/a@b"]
LOOPBACK = ["localhost", "127.0.0.1", "[::1]"]
BAD_CHARS = '"<>\\^`{|}'


def urls():
    for s, c, h, p, t in product(SCHEMES, CREDS, HOSTS, PORTS, TAILS):
        yield f"{s}://{c}{h}{p}{t}"


# The reference: where an HTTP client connects (RFC 3986).
def rfc(url):
    """(scheme lowercased, host lowercased, port well formed) or None."""
    scheme, sep, rest = url.partition("://")
    if not sep:
        return None
    cut = min([i for i in (rest.find("/"), rest.find("?"), rest.find("#")) if i >= 0], default=len(rest))
    authority = rest[:cut]
    hostport = authority.rpartition("@")[2]
    if hostport.startswith("["):
        end = hostport.find("]")
        host, port = hostport[: end + 1], hostport[end + 1 :]
    else:
        host, _, p = hostport.partition(":")
        port = ":" + p if ":" in hostport else ""
    port_ok = port == "" or (port[1:].isdigit() and 0 < len(port) - 1 <= 5 and int(port[1:]) <= 65535)
    return scheme.lower(), host.lower(), port_ok


# The implementation (crates/cpt-adapter/src/endpoint.rs), as written.
def origin(url):
    if not all(33 <= ord(ch) <= 126 and ch not in BAD_CHARS for ch in url):
        return None
    scheme, sep, rest = url.partition("://")
    if not sep:
        return None
    https = scheme.lower() == "https"
    if not https and scheme.lower() != "http":
        return None
    cut = min([i for i in (rest.find("/"), rest.find("?"), rest.find("#")) if i >= 0], default=len(rest))
    authority = rest[:cut]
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
        if not d or len(d) > 5 or not d.isdigit() or int(d) > 65535:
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


def check(carry, machine, base):
    for url in urls():
        r = rfc(url)
        if carry(url):
            if r is None or not (r[0] == "https" or (r[0] == "http" and r[1] in LOOPBACK)):
                return f"S: {url!r} may carry a secret but connects to {r}"
        if machine(url):
            if r is None or r[1] not in LOOPBACK:
                return f"M: {url!r} is said to be on this machine but connects to {r}"
        if base(url):
            rest = url.partition("://")[2]
            authority = rest.split("/")[0]
            if not carry(url) or "?" in url or "#" in url or "@" in authority:
                return f"A: {url!r} is an API base"
    for host in LOOPBACK:
        for port, tail in product(["", ":8080"], ["", "/v1"]):
            url = f"http://{host}{port}{tail}"
            if not (carry(url) and base(url) and machine(url)):
                return f"L: {url!r} is refused"
    return None


def main():
    failed = False
    got = check(may_carry_secret, on_this_machine, api_base)
    print("ok   endpoint:", got or "S, M, A, L hold for 4200 URLs")
    failed |= got is not None
    for name, carry, machine in [("prefix check", old_prefix, on_this_machine), ("prefix pricing", may_carry_secret, old_on_this_machine)]:
        got = check(carry, machine, lambda u: carry(u) and "?" not in u and "#" not in u)
        print(f"ok   mutation {name}: counterexample {got}" if got else f"FAIL mutation {name}: no counterexample")
        failed |= got is None
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
