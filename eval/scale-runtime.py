"""Time a hook call and a tick as a synthetic tree grows, on Unix.

One size is varied at a time from a small tree: folders outside the compartment (the walk
that lists the compartments), files in the compartment (the look after a shell command), and
lines in the audit log (what reads the log from its start). Everything goes through `cpt`:
the log's lines are written by hook calls.

    CPT_BIN=target/release/cpt python3 eval/scale-runtime.py
    python3 eval/scale-runtime.py --quick     # smaller sizes
    python3 eval/scale-runtime.py --check     # fail when a hook call nears its time limit
"""

import concurrent.futures as cf
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

exe = Path(os.getenv("CPT_BIN", "target/debug/cpt")).resolve()
# The hook's time limit (`hook_deadline` in src/main.rs) and the part of it past which a call
# says how long it took (`SLOW_PART` in src/hook.rs).
LIMIT_MS = 25_000
SLOW_MS = LIMIT_MS / 5
REPEATS = 5


def hook(env, cwd, event, tool, tool_input, session):
    payload = json.dumps(
        {
            "hook_event_name": event,
            "session_id": session,
            "cwd": str(cwd),
            "tool_name": tool,
            "tool_input": tool_input,
        }
    )
    t = time.monotonic()
    o = subprocess.run(
        [exe, "hook", "claude"],
        cwd=cwd,
        env=env,
        input=payload,
        capture_output=True,
        check=False,
        text=True,
        timeout=60,
    )
    ms = (time.monotonic() - t) * 1000
    assert not o.returncode and "deny" not in o.stdout, (o.stdout[:300], o.stderr[:300])
    return ms


def bench(dirs, files, lines):
    with tempfile.TemporaryDirectory() as d:
        b = Path(d).resolve()
        r, s, c = b / "work", b / "state", b / "config"
        a = r / "a"
        for f in [a, s, c]:
            f.mkdir(parents=True)
        (r / ".cpt-root.toml").touch()
        (a / ".label.toml").write_text('compartment = "company-a"\n')
        (a / "secret.md").write_text("ok")
        # Folders a build leaves beside the compartments: 20 to a folder, two levels.
        for i in range(dirs):
            (r / "vendor" / f"p{i // 20}" / f"d{i}").mkdir(parents=True)
        for i in range(files):
            p = a / "src" / f"m{i // 100}" / f"f{i}.txt"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(f"file {i}\n")
        env = {
            "PATH": os.environ["PATH"],
            "HOME": str(b),
            "CPT_CONFIG_DIR": str(c),
            "CPT_STATE_DIR": str(s),
            "CPT_SESSION": "company-a",
            "CPT_RUN": "scale",
        }
        read = lambda i: hook(env, a, "PreToolUse", "Read", {"file_path": "secret.md"}, f"s{i}")
        # Each allowed read is one line of the log.
        with cf.ThreadPoolExecutor(8) as pool:
            list(pool.map(read, range(lines)))
        shell = {"command": "ls"}
        # The first look after a shell command takes the snapshot; the later ones compare.
        hook(env, a, "PostToolUse", "Bash", shell, "s")

        def tick():
            t = time.monotonic()
            o = subprocess.run(
                [exe, "autonomy", "tick"],
                cwd=r,
                env={k: v for k, v in env.items() if k not in ("CPT_SESSION", "CPT_RUN")},
                capture_output=True,
                check=False,
                text=True,
                timeout=120,
            )
            assert not o.returncode, (o.stdout[:300], o.stderr[:300])
            return (time.monotonic() - t) * 1000

        tick()
        timed = {
            "read": lambda: read("r"),
            "shell": lambda: hook(env, a, "PreToolUse", "Bash", shell, "s"),
            "after-shell": lambda: hook(env, a, "PostToolUse", "Bash", shell, "s"),
            "tick": tick,
        }
        out = {k: statistics.median(f() for _ in range(REPEATS)) for k, f in timed.items()}
        v = subprocess.run(
            [exe, "audit", "verify"],
            cwd=r,
            env=env,
            text=True,
            capture_output=True,
            check=False,
            timeout=120,
        )
        assert not v.returncode and json.loads(v.stdout)["ok"], (v.stdout, v.stderr)
        slow = subprocess.run(
            [exe, "audit", "show"],
            cwd=r,
            env=env,
            text=True,
            capture_output=True,
            check=False,
            timeout=120,
        ).stdout.count("slow-hook")
        print(
            dirs,
            files,
            lines,
            *[round(out[k], 1) for k in timed],
            slow,
            flush=True,
        )
        return out


if __name__ == "__main__":
    small, large = ((100, 100, 100), (2000, 2000, 500)) if "--quick" in sys.argv else ((100, 100, 100), (20000, 20000, 3000))
    print("folders files log_lines read_ms shell_ms after_shell_ms tick_ms slow_hook_lines")
    worst = 0.0
    for i in [None, 0, 1, 2]:
        size = [large[k] if k == i else small[k] for k in range(3)]
        got = bench(*size)
        worst = max(worst, *[got[k] for k in ("read", "shell", "after-shell")])
    # A broad bound: a hook call that takes a fifth of its limit at these sizes is a stall.
    if "--check" in sys.argv and worst > SLOW_MS:
        raise SystemExit(f"a hook call took {worst:.0f} ms, more than a fifth of its {LIMIT_MS} ms limit")
