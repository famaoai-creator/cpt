#!/usr/bin/env python3
"""dev connector: cargo builds and tests as MCP tools, for compartments whose role has
no shell. Every call comes through cpt's act gate. The connector runs outside sessions,
in the operator's context; it restricts `dir` to ALLOWED_ROOT (env, default: none ->
refuse everything).

Tools:
  cargo_test  `cargo test` in the checkout.
  checks      the operator's checks, in order, each a command (env DEV_MCP_CHECKS: a JSON
              list of {"name", "argv"}; default: cargo clippy on all targets, warnings as
              errors). The commands are the operator's, never the checkout's or an agent's:
              the implementer changes the code, not what checks it.
  publish     the change as a pull request: a new branch from the checkout's changes, one
              commit, pushed, a PR opened with `gh` (title and body from the newest note in
              DEV_MCP_NOTES, the work's change notes). It goes to the person's review; it
              never merges. A write outside the machine: the process asks for it through
              cpt's act decision (a rule or the person)."""
import datetime, glob, json, os, subprocess, sys

ALLOWED = os.environ.get("DEV_MCP_ALLOWED_ROOT", "")
DEFAULT_DIR = os.environ.get("DEV_MCP_DEFAULT_DIR", "")
NOTES = os.environ.get("DEV_MCP_NOTES", "")
BASE = os.environ.get("DEV_MCP_BASE", "main")
REMOTE = os.environ.get("DEV_MCP_REMOTE", "origin")
DEFAULT_CHECKS = [{"name": "clippy", "argv": ["cargo", "clippy", "--offline", "--all-targets", "--", "-D", "warnings"]}]

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def result(rid, res):
    send({"jsonrpc": "2.0", "id": rid, "result": res})

def error(rid, code, message):
    send({"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}})

def checks_of():
    raw = os.environ.get("DEV_MCP_CHECKS", "")
    if not raw:
        return DEFAULT_CHECKS, None
    try:
        v = json.loads(raw)
    except json.JSONDecodeError as e:
        return None, f"DEV_MCP_CHECKS is not JSON: {e}"
    if not isinstance(v, list) or not v or len(v) > 20 or not all(
        isinstance(c, dict) and isinstance(c.get("name"), str) and isinstance(c.get("argv"), list) and c["argv"]
        and all(isinstance(a, str) for a in c["argv"]) for c in v):
        return None, "DEV_MCP_CHECKS: a list of 1 to 20 {\"name\": \"...\", \"argv\": [\"cmd\", ...]}"
    return v, None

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
}, {
    "name": "checks",
    "description": "Run the operator's checks (lint, models, boundaries) in the checkout, in order; stops at the first that fails. Returns status success/failure, each check's result and the failing one's output tail.",
    "inputSchema": {"type": "object", "properties": {"dir": {"type": "string"}}}
}, {
    "name": "publish",
    "description": "Open a pull request from the checkout's changes: a new branch, one commit, pushed, a PR for the person to review (never merged here). Title and body from the newest change note. Returns status success/failure and the PR's url.",
    "inputSchema": {"type": "object", "properties": {"dir": {"type": "string"}}}
}]

def checkout(args):
    """The checkout's real path, or an error answer."""
    d = args.get("dir", "") or DEFAULT_DIR
    if not ALLOWED or not os.path.isdir(ALLOWED):
        return None, ({"status": "error", "summary": "connector is not configured (DEV_MCP_ALLOWED_ROOT)"}, True)
    real = os.path.realpath(d)
    root = os.path.realpath(ALLOWED)
    if not (real == root or real.startswith(root + os.sep)) or not os.path.isdir(real):
        return None, ({"status": "error", "summary": "dir is outside the allowed root or missing"}, True)
    return real, None

def run(cmd, cwd, timeout=1500, env=None):
    try:
        p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return 124, f"{cmd[0]} timed out"
    except OSError as e:
        return 127, str(e)
    return p.returncode, (p.stdout + p.stderr)

def checks(args):
    real, bad = checkout(args)
    if bad:
        return bad
    todo, err = checks_of()
    if err:
        return {"status": "error", "summary": err}, True
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = os.path.join(real, ".sf-target")
    ran = []
    for c in todo:
        code, out = run(c["argv"], real, env=env)
        ran.append({"name": c["name"], "exit": code})
        if code != 0:
            tail = out[-3500:]
            return {"status": "failure", "failed": c["name"], "checks": ran, "summary": tail[-240:], "output_tail": tail}, True
    return {"status": "success", "checks": ran, "summary": ", ".join(c["name"] for c in ran) + " passed"}, False

def note():
    """The newest change note: (title, body)."""
    files = sorted(glob.glob(os.path.join(NOTES, "*.md")), key=os.path.getmtime) if NOTES else []
    if not files:
        return "Change from the software factory", "(no change note)"
    text = open(files[-1], encoding="utf-8", errors="replace").read()[:60000]
    first = next((l.lstrip("# ").strip() for l in text.splitlines() if l.strip()), "")
    return (first[:100] or "Change from the software factory"), text

def publish(args):
    real, bad = checkout(args)
    if bad:
        return bad
    git = lambda *a: run(["git", *a], real, timeout=300)
    code, out = git("status", "--porcelain")
    if code != 0:
        return {"status": "error", "summary": "not a git checkout: " + out[-200:]}, True
    changed = [l for l in out.splitlines() if l.strip() and not l[3:].startswith(".sf-target")]
    if not changed:
        return {"status": "failure", "summary": "nothing to publish: the checkout has no changes"}, True
    title, body = note()
    branch = "cpt-sf/" + datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%d-%H%M%S")
    steps = [
        ("switch", ["switch", "-c", branch]),
        ("add", ["add", "-A", "--", ".", ":(exclude).sf-target"]),
        ("commit", ["-c", "user.name=cpt software-factory", "-c", "user.email=software-factory@cpt.invalid", "commit", "-m", title, "-m", "Opened by cpt's software-factory kit after cargo test and the operator's checks passed."]),
        ("push", ["-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential", "push", REMOTE, branch]),
    ]
    for name, a in steps:
        code, out = git(*a)
        if code != 0:
            return {"status": "failure", "failed": name, "branch": branch, "summary": out[-240:], "output_tail": out[-3500:]}, True
    body += "\n\n---\nOpened by cpt's software-factory kit: cargo test and the operator's checks passed. A person reviews and merges."
    code, out = run(["gh", "pr", "create", "--base", BASE, "--head", branch, "--title", title, "--body", body], real, timeout=300)
    if code != 0:
        return {"status": "failure", "failed": "pr", "branch": branch, "summary": out[-240:], "output_tail": out[-3500:]}, True
    url = next((l.strip() for l in out.splitlines() if l.strip().startswith("http")), "")
    # Back to the base: the next issue starts from it, not from this change.
    git("switch", BASE)
    return {"status": "success", "branch": branch, "url": url, "summary": url or out[-240:]}, False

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
            tool = {"cargo_test": cargo_test, "checks": checks, "publish": publish}.get(params.get("name"))
            if tool is None:
                error(rid, -32602, "unknown tool")
                continue
            values, failed = tool(params.get("arguments") or {})
            text = values.get("output_tail") or values.get("summary", "")
            result(rid, {"content": [{"type": "text", "text": text}],
                         "structuredContent": {k: v for k, v in values.items() if k != "output_tail"},
                         "isError": failed and values.get("status") == "error"})
        elif rid is not None:
            error(rid, -32601, "method not found")

if __name__ == "__main__":
    main()
