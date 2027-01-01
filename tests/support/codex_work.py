"""Transport pilot for tests/codex_work.rs. Uses a disposable Codex home and no model."""
import json
import os
from pathlib import Path
import signal
import statistics
import subprocess
import sys
import time
from contextlib import contextmanager

_, root, cpt, grant_file, codex, case = sys.argv
home = Path(root) / "client"
home.mkdir(exist_ok=True)
(home / "config.toml").write_text(f"""[features]
apps=false
hooks=false
[mcp_servers.cpt]
command = {json.dumps(cpt)}
args = ["mcp","--external"]
cwd = {json.dumps(root + "/tree")}
[mcp_servers.cpt.env]
CPT_EXTERNAL_GRANT_FILE = {json.dumps(grant_file)}
CPT_CONFIG_DIR = {json.dumps(root + "/config")}
CPT_STATE_DIR = {json.dumps(root + "/state")}
""")
trace = []


def timeout(*_):
    raise TimeoutError("Codex app-server did not respond")


@contextmanager
def client():
    env = dict(PATH=os.environ["PATH"], HOME=str(home), CODEX_HOME=str(home), TMPDIR=root)
    proc = subprocess.Popen([codex, "app-server"], cwd=home, env=env, stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    seq = 0

    def rpc(method, **params):
        nonlocal seq
        seq += 1
        print(json.dumps(dict(method=method, params=params, id=seq)), file=proc.stdin, flush=True)
        for _ in range(256):
            line = proc.stdout.readline(2**20)
            if not line.endswith("\n"):
                raise RuntimeError("closed or oversized app-server reply")
            msg = json.loads(line)
            if msg.get("id") == seq:
                if "error" in msg:
                    raise RuntimeError(f"{method} failed, code {msg['error'].get('code')}")
                return msg["result"]
        raise RuntimeError("too many notifications")

    def call(name, expected_error=None, **args):
        r = rpc("mcpServer/tool/call", threadId=thread, server="cpt", tool=name, arguments=args)
        text = r["content"][0]["text"]
        trace.append((name, len(text.encode())))
        assert bool(r.get("isError")) == bool(expected_error), name
        if expected_error:
            assert r["structuredContent"]["kind"] == expected_error
            return r["structuredContent"]
        return text if name == "work_deliver" else json.loads(text)

    signal.alarm(90)
    try:
        rpc("initialize", clientInfo=dict(name="cpt_eval", version="1"))
        print('{"method":"initialized","params":{}}', file=proc.stdin, flush=True)
        thread = rpc("thread/start", cwd=str(home), approvalPolicy="never",
                     sandbox="read-only", ephemeral=True)["thread"]["id"]
        yield call
    finally:
        signal.alarm(0)
        proc.stdin.close()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


def find(rows):
    return next((w["id"] for w in rows if w["goal"] == "Review quarterly report"), None)


def overview(call, compact):
    options = dict(query="quarterly", status="open", limit=5, compact=True) if compact else {}
    b = call("briefing", **options)
    assert b["scope"]["compartment"] == "demo"
    assert b["agenda"][0]["title"] == "Quarterly review"
    assert b["pending_decisions"][0]["title"] == "Confirm reporting period"
    wid = find(b["active"]) or find(call("work_list"))
    assert wid == "w1"
    resume(call, compact)


def selection_bytes(call):
    # Same synthetic titles without CPT. Measure selection only, before resume.
    rows = [dict(id="w1", goal="Review quarterly report")]
    rows.extend(dict(id=f"w{i+1}", goal=f"Review draft {i}") for i in range(1, int(case)))
    query = "report review"
    matches = [row for row in rows if all(term in row["goal"].lower() for term in query.split())]
    assert len(matches) == 1
    trace.clear()
    page = call("briefing", query=query, all_terms=True, compact=True, limit=1)
    assert page["active_count"] == len(rows) and page["matched_count"] == 1
    assert page["active"][0]["id"] == matches[0]["id"]
    assert page["active"][0]["goal"] == matches[0]["goal"]

    def size(data):
        return len(json.dumps(data, separators=(",", ":")).encode())

    print(json.dumps(dict(size=len(rows), scenario="selection_bytes", plain=size(rows),
                          locally_filtered=size(matches), briefing=trace[-1][1])))


def separated_terms(call, compact):
    options = dict(query="report review", compact=True, limit=1)
    page = call("briefing", all_terms=compact, **options)
    if compact:
        assert page["search_hint"] == "inspect_resume"
    else:
        assert page["matched_count"] == 0
        page = call("briefing", query="quarterly", compact=True, limit=1)
    assert page["matched_count"] == 1 and find(page["active"]) == "w1"
    resume(call, True)


def resume(call, compact):
    w = call("resume", id="w1", compact=compact)
    assert w["evidence_status"] == "gaps" and w["artifact_gaps"]
    assert w["next_action"]["tool"] == "work_evidence"
    assert "v1 verified" in w["work"]["notes"][0]
    return w["next_action"]


def compare(call, scenario):
    samples = [[], []]
    metrics = []
    for compact in (False, True):
        scenario(call, compact)
    for i in range(8):
        for compact in (i % 2, 1 - i % 2):
            trace.clear()
            start = time.perf_counter()
            scenario(call, bool(compact))
            samples[compact].append((time.perf_counter() - start) * 1000)
            if i == 0:
                metrics.append(dict(calls=len(trace), bytes=sum(n for _, n in trace)))
    for m, times in zip(metrics, samples):
        m["median_ms"] = round(statistics.median(times), 2)
    print(json.dumps(dict(size=int(case), scenario=scenario.__name__, full=metrics[0], compact=metrics[1])))
    assert metrics[1]["calls"] == (1 if scenario == resume else 2)
    assert metrics[1]["bytes"] < metrics[0]["bytes"]


signal.signal(signal.SIGALRM, timeout)
with client() as call:
    if case == "hold":
        assert call("resume", id="w2", compact=True)["next_action"]["kind"] == "held"
        call("work_deliver", expected_error="held", id="w2")
        assert call("work_show", id="w2")["status"] == "open"
    else:
        selection_bytes(call)
        compare(call, overview)
        if case == "100":
            compare(call, resume)
            compare(call, separated_terms)
            err = call("work_deliver", expected_error="check_work", id="w1")
            assert err["recovery"]["tool"] == "resume"
            step = resume(call, True)
            assert step["executable"] and call(step["tool"], **step["arguments"])["ok"]

if case == "100":
    with client() as call:
        w = call("resume", id="w1", compact=True)
        step = w["next_action"]
        assert w["evidence_status"] == "verified" and step["executable"] and step["tool"] == "work_deliver"
        call(step["tool"], **step["arguments"])
        assert call("resume", id="w1")["next_action"]["kind"] == "review"
