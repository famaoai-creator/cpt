"""cpt_https for Python: how a connector asks its service, with a bearer token, for JSON.
Standard library only.

The token goes to the host the caller names, over https, and nowhere else: a redirect is an
error, never followed. An answer is read up to a limit. No error holds the token, the address
or what the service said: only what failed, and the status.

The canonical file is crates/cpt-client/python/cpt_https.py. A program that uses it carries a
copy next to it; tests/boundaries.rs checks every copy is this file.
"""

import json
import re
import urllib.error
import urllib.request

__all__ = ["ask", "bounded_read", "Refused"]


class Refused(ValueError):
    """The service answered with an error status, `code`."""

    def __init__(self, service, code):
        super().__init__(f"{service} service answered HTTP {code}")
        self.code = code


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


_OPENER = urllib.request.build_opener(_NoRedirect)


def bounded_read(stream, limit, what):
    """All of `stream`, which holds at most `limit` bytes."""
    data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{what} exceeded {limit} bytes")
    return data


def ask(service, host, path, token, token_name, body=None, limit=1024 * 1024, timeout=20):
    """What `https://<host><path>` answers, as JSON. With `body` (JSON) it is a POST.

    `service` names the service in errors (e.g. "mail"), and `token_name` the variable that
    holds the token. Raises Refused for an error status and ValueError for anything else."""
    if not re.fullmatch(r"[a-z0-9-]+(\.[a-z0-9-]+)+", host) or not path.startswith("/"):
        raise ValueError(f"{service} service: a host name and a path from its root are needed")
    if not token:
        raise ValueError(f"{token_name} is not configured")
    if not token.isascii() or any(ord(c) < 33 or ord(c) == 127 for c in token):
        raise ValueError(f"{token_name} contains invalid characters")
    headers = {"Accept": "application/json", "Authorization": "Bearer " + token}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json; charset=utf-8"
        data = json.dumps(body).encode("utf-8")
    request = urllib.request.Request(f"https://{host}{path}", data=data, headers=headers)
    try:
        with _OPENER.open(request, timeout=timeout) as response:
            if response.status not in (200, 201):
                raise Refused(service, response.status)
            answer = bounded_read(response, limit, f"{service} response")
    except urllib.error.HTTPError as e:
        raise Refused(service, e.code) from None
    except urllib.error.URLError as e:
        raise ValueError(f"{service} service could not be reached") from e
    try:
        return json.loads(answer.decode("utf-8"))
    except (ValueError, RecursionError):
        raise ValueError(f"{service} service answered something else than JSON") from None
