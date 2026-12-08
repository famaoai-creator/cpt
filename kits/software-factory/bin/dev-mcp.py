#!/usr/bin/env python3
"""dev connector: cargo builds and tests as MCP tools, for compartments whose role has
no shell. Every call comes through cpt's act gate. The connector runs outside sessions,
in the operator's context; it restricts `dir` to ALLOWED_ROOT (env, default: none ->
refuse everything)."""
import json, os, subprocess, sys

ALLOWED = os.environ.get("DEV_MCP_ALLOWED_ROOT", "")
DEFAULT_DIR = os.environ.get("DEV_MCP_DEFAULT_DIR", "")

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def result(rid, res):
    send({"jsonrpc": "2.0", "id": rid, "result": res})

def error(rid, code, message):
    send({"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}})

TOOLS = [{
    "name": "cargo_test",
    "description": "Run `cargo test` (or one test target/filter) in a checkout. Arguments: dir (absolute, under the allowed root), optional test (e.g. --test matter), optional filter. Returns status success/failure and the tail of the output.",
    "inputSchema": {
        "type": "object",
        "properties": {
            "dir": {"type": "string"},
            "test": {"type": "string"},
            "filter": {"type": "string"}
        },
        "required": ["dir"]
    }
}]

def cargo_test(args):
    d = args.get("dir", "") or DEFAULT_DIR
    if not ALLOWED or not os.path.isdir(ALLOWED):
        return {"status": "error", "summary": "connector is not configured (DEV_MCP_ALLOWED_ROOT)"}, True
    real = os.path.realpath(d)
    root = os.path.realpath(ALLOWED)
    if not (real == root or real.startswith(root + os.sep)) or not os.path.isdir(real):
        return {"status": "error", "summary": "dir is outside the allowed root or missing"}, True
    if not os.path.isfile(os.path.join(real, "Cargo.toml")):
        return {"status": "error", "summary": "no Cargo.toml in dir"}, True
    # Keep Cargo off the network. A committed lockfile is also kept unchanged; a fresh
    # library checkout often has none, and `--offline` can still resolve a dependency-free
    # or already cached lockfile there, whereas `--locked` fails before compiling.
    cmd = ["cargo", "test", "--offline"]
    if os.path.isfile(os.path.join(real, "Cargo.lock")):
        cmd.append("--locked")
    if args.get("test"):
        cmd += ["--test", args["test"]]
    if args.get("filter"):
        cmd += [args["filter"]]
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = os.path.join(real, ".sf-target")
    try:
        p = subprocess.run(cmd, cwd=real, env=env, capture_output=True, text=True, timeout=1500)
    except subprocess.TimeoutExpired:
        return {"status": "error", "summary": "cargo test timed out (25m)"}, True
    tail = (p.stdout + p.stderr)[-3500:]
    status = "success" if p.returncode == 0 else "failure"
    return {"status": status, "summary": tail[-240:], "command": " ".join(cmd), "exit": p.returncode, "output_tail": tail}, p.returncode != 0

def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        method = msg.get("method", "")
        rid = msg.get("id")
        if method == "initialize":
            result(rid, {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}},
                         "serverInfo": {"name": "dev", "version": "1"}})
        elif method == "tools/list":
            result(rid, {"tools": TOOLS})
        elif method == "tools/call":
            params = msg.get("params", {})
            if params.get("name") != "cargo_test":
                error(rid, -32602, "unknown tool")
                continue
            values, failed = cargo_test(params.get("arguments") or {})
            text = values.get("output_tail") or values.get("summary", "")
            result(rid, {"content": [{"type": "text", "text": text}],
                         "structuredContent": {k: v for k, v in values.items() if k != "output_tail"},
                         "isError": failed and values.get("status") == "error"})
        elif rid is not None:
            error(rid, -32601, "method not found")

if __name__ == "__main__":
    main()
