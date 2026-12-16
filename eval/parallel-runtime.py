"""Exercise separate CLI processes against a shared synthetic tree on Unix."""

import concurrent.futures as cf
import hashlib
import json
import math
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

exe = Path(os.getenv("CPT_BIN", "target/debug/cpt")).resolve()


def bench(k, p, n):
    with tempfile.TemporaryDirectory() as d:
        b = Path(d).resolve()
        r = b / "work"
        a = r / "a"
        s = b / "state"
        q = s / "queue"
        c = b / "config"
        for f in [a, q, c]:
            f.mkdir(parents=True)
        (r / ".cpt-root.toml").touch()
        (a / ".label.toml").write_text('compartment = "company-a"\n')
        (a / "secret.md").write_text("ok")
        env = {
            "PATH": os.environ["PATH"],
            "HOME": str(b),
            "CPT_CONFIG_DIR": str(c),
            "CPT_STATE_DIR": str(s),
        }
        if k >= 0:
            h = hashlib.sha256(os.fsencode(r)).hexdigest()
            rows = [
                dict(
                    tree=h,
                    id=f"q{i}",
                    compartment="company-a",
                    kind="inform",
                    decision="inform",
                    subject=f"bench{i}",
                    title="Sample",
                    created=int(time.time()),
                    state="open",
                    **{"from": "bench"},
                )
                for i in range(k)
            ]
            (q / "queue.json").write_text(
                json.dumps({"next": k + 1, "questions": rows})
            )

        def one(i):
            t = time.monotonic()
            if k < 0:
                payload = json.dumps(
                    {
                        "hook_event_name": "PreToolUse",
                        "session_id": f"s{i}",
                        "cwd": str(a),
                        "tool_name": "Read",
                        "tool_input": {"file_path": "secret.md"},
                    }
                )
                o = subprocess.run(
                    [exe, "hook", "claude"],
                    cwd=a,
                    env=dict(env, CPT_SESSION="company-a"),
                    input=payload,
                    capture_output=True,
                    check=False,
                    text=True,
                    timeout=30,
                )
            else:
                o = subprocess.run(
                    [exe, "queue", "list"],
                    cwd=r,
                    env=env,
                    capture_output=True,
                    check=False,
                    text=True,
                    timeout=30,
                )
            dur = (time.monotonic() - t) * 1000
            assert not o.returncode, (o.stderr, o.stdout[:200])
            if k < 0:
                assert "deny" not in o.stdout, o.stdout
            else:
                items = json.loads(o.stdout)["items"]
                assert len(items) == k and {item["id"] for item in items} == {
                    row["id"] for row in rows
                }, o.stdout[:300]
            return dur

        one(-1)
        with cf.ThreadPoolExecutor(p) as pool:
            t = time.monotonic()
            times = list(pool.map(one, range(n)))
            elapsed = time.monotonic() - t
        if k < 0:
            log = (r / ".cpt/audit.jsonl").read_text().splitlines()
            assert len(log) == n + 1, (len(log), log[0][:300])
            assert {json.loads(x)["agent_session"] for x in log} == {
                f"s{i}" for i in range(-1, n)
            } and all(json.loads(x)["allowed"] for x in log)
            v = subprocess.run(
                [exe, "audit", "verify"],
                cwd=r,
                env=env,
                text=True,
                capture_output=True,
                check=False,
                timeout=30,
            )
            assert not v.returncode, (v.stdout, v.stderr)
            assert json.loads(v.stdout)["ok"]
        p95 = sorted(times)[math.ceil(0.95 * n) - 1]
        print(
            "hook" if k < 0 else f"queue-{k}",
            p,
            n,
            *[
                round(x, 1)
                for x in [n / elapsed, statistics.median(times), p95, max(times)]
            ],
            flush=True,
        )
        return p95


if __name__ == "__main__":
    print("operation concurrency requests requests/s p50_ms p95_ms max_ms")
    for k in [-1, 0, 500]:
        latencies = {}
        for p in [1, 4, 8, 16]:
            latencies[p] = bench(k, p, 160 if k < 0 else 48)
        # A broad bound catches severe stalls without fixing a throughput target to one runner.
        if "--check" in sys.argv and latencies[16] > max(5000, 32 * latencies[1]):
            raise SystemExit(
                f"Excessive latency under contention for workload {k}: {latencies}"
            )
