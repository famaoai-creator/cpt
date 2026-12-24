"""A request to a page a program serves on this machine: who is not let in sends no body.

Code: crates/cpt-client/src/http.rs `read_head`, `read_body`, `local_page`;
projects/console/src/server.rs `read_request`, `allowed`;
projects/companion/src/server/http.rs `read_http_request`, `check_loopback_origin`, `has_key`,
projects/companion/src/server/mod.rs `handle_connection`, `handle`
Property: H1: a body is given room and read only for a request that is the page's own
(Host is this page, Origin if given is this page, Sec-Fetch-Site if given is same-origin or
none) and carries the key where the program asks one, and only up to its path's limit.
H2: no handler that needs the key runs without it. H3: both programs decide "the page's own"
the same way for the same headers.
Result: holds for all 1,080 requests of the model, for the console and the companion. The
companion as it was (the body read first, the checks in the handler) fails H1: a page of
another site, or a request with no key, made it hold up to 8 MiB. A copy of the
check that refuses only `cross-site` (how two copies come apart) fails H3 for `same-site`.

A request is: its Host (this page, another name of this machine, none), its Origin (none,
this page, another), its Sec-Fetch-Site (none given, same-origin, none, same-site,
cross-site), whether it carries the key, its method (GET, POST), its path (a static page, an
API path), and a body that is absent, within the limit, or over it. The companion asks the
key of every request but a GET before the body and gives a GET no body; the console asks it
of every API path. Not modelled: the bounds on lines and headers (`read_head` refuses them
before anything here), and what a handler does once it runs.
"""
import itertools
import sys

HOSTS = ("this", "other", "missing")
ORIGINS = ("missing", "this", "other")
SITES = ("missing", "same-origin", "none", "same-site", "cross-site")
METHODS = ("GET", "POST")
PATHS = ("static", "api")
BODIES = ("none", "within", "over")


def local_page(host, origin, site, only_cross_site=False):
    """`cpt_client::http::local_page`."""
    if host != "this":
        return False
    if origin == "other":
        return False
    if only_cross_site:
        return site != "cross-site"
    return site in ("missing", "same-origin", "none")


def console(req, only_cross_site=False):
    """What happens to a request: (body read, handler run with the key checked)."""
    host, origin, site, key, method, path, body = req
    local = local_page(host, origin, site, only_cross_site)
    permitted = local and (path != "api" or key)
    if body == "over" or not permitted:
        return False, False, local
    return body == "within", True, local


def companion(req, body_first=False):
    host, origin, site, key, method, path, body = req
    local = local_page(host, origin, site)
    if body_first:
        if body == "over":
            return False, False, local
        read = body == "within"
        return read, local and (key or (method == "GET" and path == "static")), local
    permitted = local and (method == "GET" or key)
    if not permitted:
        return False, False, local
    # A GET carries no body; anything else up to its path's limit.
    if (method == "GET" and body != "none") or body == "over":
        return False, False, local
    # The handler: static pages need no key, everything else does.
    runs = key or (method == "GET" and path == "static")
    return body == "within", runs, local


def check(name, serve, needs_key):
    bad = []
    for req in itertools.product(HOSTS, ORIGINS, SITES, (False, True), METHODS, PATHS, BODIES):
        host, origin, site, key, method, path, body = req
        read, runs, local = serve(req)
        own = host == "this" and origin != "other" and site in ("missing", "same-origin", "none")
        if read and not (own and (key or not needs_key(req)) and body == "within"):
            bad.append(("H1: a body was read for a request that is not let in", req))
        if runs and needs_key(req) and not key:
            bad.append(("H2: a handler that needs the key ran without it", req))
        if local != own:
            bad.append(("H3: the page's own is decided another way", req))
    return name, bad


def main():
    console_key = lambda r: r[5] == "api"  # noqa: E731
    # The companion's handler serves its static pages to a GET without the key; a body is
    # only ever read with the key.
    companion_key = lambda r: not (r[4] == "GET" and r[5] == "static")  # noqa: E731
    body_needs_key = lambda r: True  # noqa: E731
    ok = True
    total = len(HOSTS) * len(ORIGINS) * len(SITES) * 2 * len(METHODS) * len(PATHS) * len(BODIES)
    for name, bad in [
        check("console", console, console_key),
        check("companion", companion, companion_key),
        check("companion: a body only with the key", companion, body_needs_key),
    ]:
        # The last check is H1 alone, with the key asked of every body.
        bad = [b for b in bad if not (name.endswith("with the key") and not b[0].startswith("H1"))]
        print(f"  {'OK  ' if not bad else 'FAIL'} {name}: {'holds for all ' + str(total) + ' requests' if not bad else bad[0]}")
        ok &= not bad
    print("  variants (each must fail):")
    for name, bad in [
        check("companion, the body read before the checks", lambda r: companion(r, body_first=True), companion_key),
        check("a copy that refuses only cross-site", lambda r: console(r, only_cross_site=True), console_key),
    ]:
        print(f"  {'OK  ' if bad else 'FAIL'} {name}: {'counterexample found: ' + bad[0][0] if bad else 'no counterexample'}")
        ok &= bool(bad)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
