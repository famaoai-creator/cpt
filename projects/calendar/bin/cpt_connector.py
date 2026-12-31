"""cpt_connector for Python: the stdio side of a connector, an MCP server that offers tools
and answers one call at a time. Standard library only.

The same contract as `serve` of crates/cpt-client/src/connector.rs:

  * `serve(name, version, tools, call)` answers `initialize` (the version the client names, or
    PROTOCOL), `ping`, `tools/list` and `tools/call`, until stdin or stdout closes;
  * `call(name, arguments)` answers the MCP result of a tool: `text(...)`, or `failure(...)`
    for a call that failed; it raises `Refusal` for what is not a call of a tool it has
    (`unknown_tool`);
  * a message without an id asks for no answer; one that is no request (not JSON, longer than
    MAX_LINE, an id that is no string or whole number) is refused with a null id, and the
    next one is read.

Any other exception of `call` is not answered: it ends the connector, and cpt records the
call's outcome as unknown. Only the connector knows whether something was done before it
raised, so a connector catches what it can answer for and says `failure(...)`; one that
moves money or makes a file lets through what it cannot vouch for.

The canonical file is crates/cpt-client/python/cpt_connector.py. A program that uses it
carries a copy next to it; tests/python_client.rs checks every copy is this file.
"""

import json
import sys

__all__ = ["serve", "text", "failure", "one_line", "Refusal", "unknown_tool", "INVALID_PARAMS", "METHOD_NOT_FOUND", "PROTOCOL", "MAX_LINE"]

# The MCP version answered when the client names none, as cpt's own.
PROTOCOL = "2025-06-18"

# The most of one message read; a longer one is skipped, never held in memory.
MAX_LINE = 1024 * 1024

# JSON-RPC's codes.
PARSE_ERROR = -32700
INVALID_REQUEST = -32600
METHOD_NOT_FOUND = -32601
INVALID_PARAMS = -32602


class Refusal(Exception):
    """A request answered with a JSON-RPC error: nothing was done."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message


def unknown_tool():
    return Refusal(INVALID_PARAMS, "unknown tool")


def text(said, structured=None, failed=False):
    """A tool's result: one text and, where given, its structured content."""
    out = {"content": [{"type": "text", "text": said}]}
    if structured is not None:
        out["structuredContent"] = structured
    return {**out, "isError": failed}


def one_line(said, limit=500):
    """What went wrong, on one short line."""
    return " ".join(str(said).split())[:limit]


def failure(said):
    """The result of a call that failed: `said` is the exception or the words. The asker may ask
    again, so it is not for a call that may have done its work."""
    message = one_line(said)
    return text(message, {"status": "error", "error": message}, True)


def _lines(stream):
    """The messages of `stream`, each at most MAX_LINE bytes; None for a longer one."""
    while True:
        line = stream.readline(MAX_LINE + 1)
        if not line:
            return
        if len(line) <= MAX_LINE or line.endswith(b"\n"):
            yield line
            continue
        while line and not line.endswith(b"\n"):
            line = stream.readline(MAX_LINE)
        yield None


def _request(line):
    """The request in one line: (id, method, params), or None where no answer is asked for."""
    if line is None:
        raise Refusal(INVALID_REQUEST, f"a message is at most {MAX_LINE} bytes")
    if not line.strip():
        return None
    try:
        msg = json.loads(line.decode("utf-8"))
    except (ValueError, RecursionError):
        raise Refusal(PARSE_ERROR, "a message is one line of JSON") from None
    if not isinstance(msg, dict):
        raise Refusal(INVALID_REQUEST, "a message is a JSON object")
    rid = msg.get("id")
    if rid is None:
        return None
    if isinstance(rid, bool) or not isinstance(rid, (str, int)):
        raise Refusal(INVALID_REQUEST, "a request's id is a string or a whole number")
    params = msg.get("params")
    return rid, msg.get("method"), params if isinstance(params, dict) else {}


def _send(stream, message):
    # Half a surrogate pair, which no UTF-8 text holds, is written as "?": cpt reads the rest.
    raw = json.dumps({"jsonrpc": "2.0", **message}, ensure_ascii=False).encode("utf-8", "replace")
    stream.write(raw + b"\n")
    stream.flush()


def serve(name, version, tools, call, more=None, capabilities=None):
    """Serve `tools` (their MCP definitions) on stdin and stdout until either closes.

    `more(method, params)` answers any other method, or raises `Refusal`; `capabilities` are
    those said besides `tools`."""

    def answer(method, params):
        if method == "initialize":
            asked = params.get("protocolVersion")
            return {"protocolVersion": asked if isinstance(asked, str) and 0 < len(asked) < 100 else PROTOCOL,
                    "capabilities": {"tools": {}, **(capabilities or {})}, "serverInfo": {"name": name, "version": version}}
        if method == "ping":
            return {}
        if method == "tools/list":
            return {"tools": tools}
        if method == "tools/call":
            arguments = params.get("arguments")
            arguments = {} if arguments is None else arguments
            if not isinstance(params.get("name"), str):
                raise unknown_tool()
            if not isinstance(arguments, dict):
                raise Refusal(INVALID_PARAMS, "a tool's arguments are an object")
            return call(params["name"], arguments)
        if more is None:
            raise Refusal(METHOD_NOT_FOUND, "method not found")
        return more(method, params)

    out = sys.stdout.buffer
    for line in _lines(sys.stdin.buffer):
        rid = None
        try:
            request = _request(line)
            if request is None:
                continue
            rid, method, params = request
            reply = {"result": answer(method, params)}
        except Refusal as e:
            reply = {"error": {"code": e.code, "message": e.message}}
        try:
            _send(out, {"id": rid, **reply})
        except BrokenPipeError:
            return  # nobody reads the answers any more
