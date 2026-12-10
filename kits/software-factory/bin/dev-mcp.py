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
              cpt's act decision (a rule or the person).
  workspace   this matter's own checkout: a git worktree of the base checkout at
              DEV_MCP_TREES/<matter>, from the remote's newest DEV_MCP_BASE (fetched; the
              local one when the remote cannot be reached). Matters run at once, each in its own
              tree (the process's `slots` say how many).
  release     a matter's tree and its build output removed (a dropped matter's).

With `matter` (the process passes {matter.id}), cargo_test, checks and publish work in that
matter's tree; publish removes the tree once the pull request is open (the branch is pushed).

What it uses of the machine, so that matters at once do not fill it (debug builds do):
  disk    builds are lean (CARGO_PROFILE_DEV_DEBUG=line-tables-only, CARGO_INCREMENTAL=0;
          DEV_MCP_LEAN=0 for the usual). The build output of all trees together is kept
          under DEV_MCP_TARGET_BUDGET_GB (default 20): over it, idle trees' output is removed,
          the longest unused first (never one a build is using: a lock). Before a tree or a
          build, at least DEV_MCP_MIN_FREE_GB (default 10) stays free: idle output is removed
          first; still short, it waits (DEV_MCP_WAIT_MINUTES, default 20) and then answers
          an error (cpt holds the matter for the person). DEV_MCP_SHARED_TARGET=<dir>: one
          build output for all trees (dependencies built once; cargo builds one at a time).
          At most DEV_MCP_MAX_TREES (default 8) trees.
  cpu     each build uses DEV_MCP_JOBS cores (default: the cores / 2) at nice DEV_MCP_NICE
          (default 10), so the machine stays usable.
  memory  a build starts only with DEV_MCP_MIN_FREE_MEM_GB (default 2) of memory available;
          short, it waits like the disk."""
import datetime, fcntl, glob, json, os, re, shutil, subprocess, sys, time

ALLOWED = os.environ.get("DEV_MCP_ALLOWED_ROOT", "")
DEFAULT_DIR = os.environ.get("DEV_MCP_DEFAULT_DIR", "")
NOTES = os.environ.get("DEV_MCP_NOTES", "")
BASE = os.environ.get("DEV_MCP_BASE", "main")
REMOTE = os.environ.get("DEV_MCP_REMOTE", "origin")
TREES = os.environ.get("DEV_MCP_TREES", "")
SHARED_TARGET = os.environ.get("DEV_MCP_SHARED_TARGET", "")
GB = 1 << 30

def num(name, default):
    try:
        v = float(os.environ.get(name, "") or default)
        return v if v >= 0 else default
    except ValueError:
        return default

MATTER = re.compile(r"^[a-z0-9][a-z0-9-]{0,47}$")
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
    "description": "Run `cargo test` (or one test target/filter) in a checkout. Arguments: matter (its tree) or dir (absolute, under the allowed root), optional test (e.g. --test matter), optional filter. Returns status success/failure and the tail of the output.",
    "inputSchema": {
        "type": "object",
        "properties": {
            "dir": {"type": "string"},
            "test": {"type": "string"},
            "filter": {"type": "string"},
            "matter": {"type": "string"}
        },
    }
}, {
    "name": "checks",
    "description": "Run the operator's checks (lint, models, boundaries) in the checkout, in order; stops at the first that fails. Returns status success/failure, each check's result and the failing one's output tail.",
    "inputSchema": {"type": "object", "properties": {"dir": {"type": "string"}, "matter": {"type": "string"}}}
}, {
    "name": "publish",
    "description": "Open a pull request from the checkout's changes: a new branch, one commit, pushed, a PR for the person to review (never merged here). Title and body from the newest change note. Returns status success/failure and the PR's url.",
    "inputSchema": {"type": "object", "properties": {"dir": {"type": "string"}, "matter": {"type": "string"}}}
}, {
    "name": "workspace",
    "description": "This matter's own checkout: a git worktree of the base at DEV_MCP_TREES/<matter> (made once; kept after). Waits for disk room first. Returns status and dir.",
    "inputSchema": {"type": "object", "properties": {"matter": {"type": "string"}}, "required": ["matter"]}
}, {
    "name": "release",
    "description": "Remove a matter's tree and its build output (a dropped matter's). Returns status.",
    "inputSchema": {"type": "object", "properties": {"matter": {"type": "string"}}, "required": ["matter"]}
}]

def tree_of(matter):
    """The matter's tree path, or None when the name or DEV_MCP_TREES is not right."""
    if not TREES or not isinstance(matter, str) or not MATTER.match(matter):
        return None
    return os.path.join(os.path.realpath(TREES), matter)

def under(real, root):
    root = os.path.realpath(root)
    return real == root or real.startswith(root + os.sep)

def checkout(args):
    """The checkout's real path (the matter's tree, with `matter`), or an error answer."""
    if not ALLOWED or not os.path.isdir(ALLOWED):
        return None, ({"status": "error", "summary": "connector is not configured (DEV_MCP_ALLOWED_ROOT)"}, True)
    if args.get("matter") is not None:
        t = tree_of(args["matter"])
        if t is None:
            return None, ({"status": "error", "summary": "matter is a matter id and DEV_MCP_TREES is set"}, True)
        if not os.path.isdir(t):
            return None, ({"status": "error", "summary": f"no tree for matter {args['matter']} (workspace makes it)"}, True)
        return t, None
    real = os.path.realpath(args.get("dir", "") or DEFAULT_DIR)
    if not (under(real, ALLOWED) or (TREES and under(real, TREES))) or not os.path.isdir(real):
        return None, ({"status": "error", "summary": "dir is outside the allowed root or missing"}, True)
    return real, None

# --- what a build uses of the machine -------------------------------------------------

def target_of(real):
    return os.path.realpath(SHARED_TARGET) if SHARED_TARGET else os.path.join(real, ".sf-target")

def size_of(d):
    total = 0
    for top, _, files in os.walk(d):
        for f in files:
            try:
                total += os.lstat(os.path.join(top, f)).st_blocks * 512
            except OSError:
                pass
    return total

def targets():
    """Every build output the connector made: (path, its lock file)."""
    if SHARED_TARGET:
        t = os.path.realpath(SHARED_TARGET)
        return [(t, t + ".lock")]
    out = []
    for d in ([os.path.realpath(DEFAULT_DIR)] if DEFAULT_DIR else []) + sorted(glob.glob(os.path.join(os.path.realpath(TREES), "*")) if TREES else []):
        out.append((os.path.join(d, ".sf-target"), os.path.join(d, ".sf-target.lock")))
    return out

def last_used(lock):
    try:
        return os.path.getmtime(lock)
    except OSError:
        return 0

def prune(keep, enough):
    """Remove idle build output (not `keep`, none a build holds), the longest unused first,
    until enough() says so. Returns what was removed."""
    removed = []
    for t, lock in sorted(targets(), key=lambda x: last_used(x[1])):
        if enough():
            break
        if t == keep or not os.path.isdir(t):
            continue
        try:
            fd = os.open(lock, os.O_RDWR | os.O_CREAT, 0o644)
        except OSError:
            continue
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            os.close(fd)
            continue  # a build is using it
        try:
            shutil.rmtree(t, ignore_errors=True)
            removed.append(t)
        finally:
            os.close(fd)
    return removed

def free_disk(at):
    try:
        return shutil.disk_usage(at).free
    except OSError:
        return 1 << 62

def free_memory():
    """Memory available now, in bytes (None: not known here)."""
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                if line.startswith("MemAvailable:"):
                    return int(line.split()[1]) * 1024
    except OSError:
        pass
    try:
        out = subprocess.run(["vm_stat"], capture_output=True, text=True, timeout=10).stdout
        page = int(re.search(r"page size of (\d+)", out).group(1))
        pages = sum(int(m) for m in re.findall(r"Pages (?:free|inactive|speculative|purgeable):\s+(\d+)", out))
        return pages * page
    except (OSError, AttributeError, ValueError, subprocess.SubprocessError):
        return None

def room(at, keep, build=True):
    """Make room for a tree or a build at `at`: idle output pruned over the budget and when
    the disk is short; then wait for disk (and memory, for a build). None, or an error answer."""
    min_free = num("DEV_MCP_MIN_FREE_GB", 10) * GB
    budget = num("DEV_MCP_TARGET_BUDGET_GB", 20) * GB
    min_mem = num("DEV_MCP_MIN_FREE_MEM_GB", 2) * GB
    sizes = {}
    def total():
        return sum(sizes.setdefault(t, size_of(t)) if os.path.isdir(t) else 0 for t, _ in targets())
    pruned = prune(keep, lambda: total() <= budget)
    pruned += prune(keep, lambda: free_disk(at) >= min_free)
    deadline = time.time() + num("DEV_MCP_WAIT_MINUTES", 20) * 60
    while True:
        disk, mem = free_disk(at), (free_memory() if build else None)
        short = []
        if disk < min_free:
            short.append(f"disk: {disk / GB:.1f} GB free, {min_free / GB:.0f} GB wanted")
        if mem is not None and mem < min_mem:
            short.append(f"memory: {mem / GB:.1f} GB available, {min_mem / GB:.0f} GB wanted")
        if not short:
            return None
        if time.time() >= deadline:
            return {"status": "error", "summary": "not enough room after waiting: " + "; ".join(short), "pruned": pruned}, True
        time.sleep(min(30, max(1, deadline - time.time())))
        pruned += prune(keep, lambda: free_disk(at) >= min_free)

def build_env(real):
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = target_of(real)
    if os.environ.get("DEV_MCP_LEAN", "1") != "0":
        env.setdefault("CARGO_PROFILE_DEV_DEBUG", "line-tables-only")
        env.setdefault("CARGO_PROFILE_TEST_DEBUG", "line-tables-only")
        env.setdefault("CARGO_INCREMENTAL", "0")
    jobs = int(num("DEV_MCP_JOBS", max(1, (os.cpu_count() or 2) // 2))) or 1
    env["CARGO_BUILD_JOBS"] = str(jobs)
    env.setdefault("RUST_TEST_THREADS", str(jobs))
    return env

class Building:
    """Held while a build uses its output: pruning leaves it alone."""
    def __init__(self, real):
        self.lock = target_of(real).rstrip("/") + ".lock"
    def __enter__(self):
        os.makedirs(os.path.dirname(self.lock), exist_ok=True)
        self.fd = os.open(self.lock, os.O_RDWR | os.O_CREAT, 0o644)
        fcntl.flock(self.fd, fcntl.LOCK_SH)
        os.utime(self.lock)
        return self
    def __exit__(self, *_):
        os.close(self.fd)

def nice():
    try:
        os.nice(int(num("DEV_MCP_NICE", 10)))
    except OSError:
        pass

def run(cmd, cwd, timeout=1500, env=None, low=False):
    try:
        p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout, preexec_fn=nice if low else None)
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
    bad = room(real, target_of(real))
    if bad:
        return bad
    env = build_env(real)
    ran = []
    with Building(real):
        for c in todo:
            code, out = run(c["argv"], real, env=env, low=True)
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
    tree = args.get("matter") is not None
    if not changed:
        return {"status": "failure", "summary": "nothing to publish: the checkout has no changes"}, True
    title, body = note()
    branch = "cpt-sf/" + datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%d-%H%M%S")
    steps = [
        ("switch", ["switch", "-c", branch]),
        ("add", ["add", "-A", "--", ".", ":(exclude).sf-target", ":(exclude).sf-target.lock"]),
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
    if tree:
        # The branch is pushed and the PR open: the tree and its output go (disk back).
        removed = remove_tree(args["matter"])
        return {"status": "success", "branch": branch, "url": url, "summary": url or out[-240:], "tree_removed": removed}, False
    # Back to the base: the next issue starts from it, not from this change.
    git("switch", BASE)
    return {"status": "success", "branch": branch, "url": url, "summary": url or out[-240:]}, False

def remove_tree(matter):
    t = tree_of(matter)
    if t is None or not os.path.isdir(t):
        return False
    shutil.rmtree(os.path.join(t, ".sf-target"), ignore_errors=True)
    run(["git", "worktree", "remove", "--force", t], os.path.realpath(DEFAULT_DIR), timeout=300)
    shutil.rmtree(t, ignore_errors=True)
    run(["git", "worktree", "prune"], os.path.realpath(DEFAULT_DIR), timeout=300)
    return True

def workspace(args):
    """The matter's own tree, made from the base when it has none."""
    t = tree_of(args.get("matter"))
    if t is None or not DEFAULT_DIR or not os.path.isdir(DEFAULT_DIR):
        return {"status": "error", "summary": "matter is a matter id, and DEV_MCP_TREES and DEV_MCP_DEFAULT_DIR are set"}, True
    if os.path.isdir(t):
        return {"status": "success", "dir": t, "summary": f"{t} (kept)"}, False
    os.makedirs(os.path.realpath(TREES), exist_ok=True)
    trees = [d for d in glob.glob(os.path.join(os.path.realpath(TREES), "*")) if os.path.isdir(d)]
    most = int(num("DEV_MCP_MAX_TREES", 8))
    if len(trees) >= most:
        idle = sorted(trees, key=os.path.getmtime)[:5]
        return {"status": "error", "summary": f"{len(trees)} trees already (DEV_MCP_MAX_TREES {most}); release the trees of dropped matters: " + ", ".join(os.path.basename(d) for d in idle)}, True
    bad = room(os.path.realpath(TREES), None, build=False)
    if bad:
        return bad
    # From the newest base the remote has (merged PRs included); the local base when the
    # remote cannot be reached.
    repo = os.path.realpath(DEFAULT_DIR)
    code, _ = run(["git", "-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential", "fetch", "-q", REMOTE, BASE], repo, timeout=300)
    start = "FETCH_HEAD" if code == 0 else BASE
    code, out = run(["git", "worktree", "add", "--detach", t, start], repo, timeout=600)
    if code != 0:
        return {"status": "error", "summary": "git worktree add: " + out[-240:]}, True
    return {"status": "success", "dir": t, "from": f"{REMOTE}/{BASE}" if start == "FETCH_HEAD" else BASE, "summary": t}, False

def release(args):
    if tree_of(args.get("matter")) is None:
        return {"status": "error", "summary": "matter is a matter id and DEV_MCP_TREES is set"}, True
    removed = remove_tree(args["matter"])
    return {"status": "success", "removed": removed, "summary": "removed" if removed else "no tree"}, False

def cargo_test(args):
    real, bad = checkout(args)
    if bad:
        return bad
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
    bad = room(real, target_of(real))
    if bad:
        return bad
    with Building(real):
        code, out = run(cmd, real, env=build_env(real), low=True)
    if code == 124:
        return {"status": "error", "summary": "cargo test timed out (25m)"}, True
    tail = out[-3500:]
    status = "success" if code == 0 else "failure"
    return {"status": status, "summary": tail[-240:], "command": " ".join(cmd), "exit": code, "output_tail": tail}, code != 0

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
            tool = {"cargo_test": cargo_test, "checks": checks, "publish": publish, "workspace": workspace, "release": release}.get(params.get("name"))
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
