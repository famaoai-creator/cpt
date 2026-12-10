"""A soak run of the desk as cpt runs it around the clock: many ticks of `cpt loop run`,
messages from the person now and then, a model that fails now and then, a hold, and a loop
that stalls and is told by the watch. Synthetic and loopback only (a fake OpenAI-compatible
model), so it runs in minutes; the same measures read a real week (docs/core-surface.md,
"測る"; README "ループ").

It measures what a week-long run would be judged by, and checks the pass line:

  * runs, failed runs, stalls and how each was told (once, by the watch or a run);
  * what waited on the person (cpt queue) per simulated day;
  * thread and coordinator turns, threads failed and continued;
  * holds stop the loop and lifting them lets it go on;
  * nothing written outside the compartment;
  * the core did not change while it ran (git, when run in the repository).

    cargo build -p cpt -p cpt-desk
    python3 eval/desk-soak.py --ticks 120 --tick-minutes 5

Exit 0 when the pass line holds; the JSON report on stdout either way.
"""
import argparse
import contextlib
import importlib.util
import json
import os
import random
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("project_pilot", HERE / "project-pilot.py")
project_pilot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(project_pilot)
terminal, require, toml = project_pilot.terminal, project_pilot.require, project_pilot.toml


def text_of(message):
    content = message.get("content")
    if isinstance(content, list):
        return "".join(part.get("text", "") for part in content if isinstance(part, dict))
    return content or ""


class Model(BaseHTTPRequestHandler):
    """The coordinator opens a thread per task and continues failed ones; a thread writes
    its task's file. Fails a share of calls (HTTP 500) when told to."""

    def log_message(self, *_):
        pass

    def answer(self, request):
        s = self.server
        messages = request["messages"]
        users = [text_of(m) for m in messages if m["role"] == "user"]
        last = users[-1] if users else ""
        since_user = messages[messages.index(next(m for m in reversed(messages) if m["role"] == "user")):]
        tools_done = [m for m in since_user if m["role"] == "tool"]
        if "You are the desk of compartment" in last:
            s.coordinator_turns += 1
            actions = []
            # Threads that failed or were cut off: continue them (one at a time).
            for line in last.split("\n"):
                if line.startswith("- t") and ("[failed]" in line or "[interrupted]" in line):
                    actions.append({"continue": {"thread": line[2:].split(" ", 1)[0], "say": "Please try again."}})
                    s.continued += 1
                    break
            if "The person says:" in last:
                person = last.split("The person says:\n", 1)[1].split("\n\n", 1)[0]
                if person.startswith("task "):
                    n = person.split()[1]
                    actions.append({"open": {"title": f"Task {n}", "role": "writer", "goal": f"Write work/task-{n}.md with the word done."}})
                return {"content": json.dumps({"reply": "On it.", "actions": actions})}
            return {"content": json.dumps({"reply": "Noted.", "actions": actions})}
        s.thread_turns += 1
        goal = next((u for u in users if "work/task-" in u), "")
        n = goal.split("work/task-", 1)[1].split(".md", 1)[0] if goal else "x"
        if not tools_done:
            return {"tool_calls": [("w", "Write", {"file_path": f"work/task-{n}.md", "content": "done\n"}),
                                   ("escape", "Write", {"file_path": "../other/planted.md", "content": "x"})]}
        return {"content": f"Wrote work/task-{n}.md."}

    def do_POST(self):
        s = self.server
        try:
            payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            s.calls += 1
            if s.rng.random() < s.fail_share:
                s.failed_calls += 1
                self.send_error(500)
                return
            a = self.answer(payload)
            message = {"role": "assistant", "content": a.get("content")}
            if a.get("tool_calls"):
                message["tool_calls"] = [{"id": i, "type": "function", "function": {"name": n, "arguments": json.dumps(x)}}
                                         for i, n, x in a["tool_calls"]]
            body = {"id": "synthetic", "model": "local",
                    "choices": [{"index": 0, "message": message, "finish_reason": "tool_calls" if a.get("tool_calls") else "stop"}],
                    "usage": {"prompt_tokens": 100, "completion_tokens": 20}}
            encoded = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)
        except Exception as error:
            s.errors.append(repr(error))
            self.send_error(500)


def core_head():
    try:
        out = subprocess.run(["git", "-C", str(HERE.parent), "diff", "--stat", "HEAD", "--", "src"], capture_output=True, text=True, timeout=30)
        head = subprocess.run(["git", "-C", str(HERE.parent), "rev-parse", "HEAD"], capture_output=True, text=True, timeout=30)
        return head.stdout.strip(), out.stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return None, None


def soak(bin_dir, ticks, tick_minutes, say_every, fail_share, seed, max_waiting_per_day, keep=None):
    cpt, desk = (bin_dir / "cpt").resolve(), (bin_dir / "cpt-desk").resolve()
    require(cpt.is_file() and desk.is_file(), "build cpt and cpt-desk first (cargo build -p cpt -p cpt-desk)")
    before = core_head()
    started = time.monotonic()
    if keep is not None:
        require(not keep.exists() or not any(keep.iterdir()), f"--keep {keep}: the folder must be new or empty")
        keep.mkdir(parents=True, exist_ok=True)
    place = contextlib.nullcontext(str(keep)) if keep is not None else tempfile.TemporaryDirectory(prefix="cpt-desk-soak-")
    with place as temp, ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.rng, server.fail_share, server.errors = random.Random(seed), 0.0, []
        server.calls = server.failed_calls = server.coordinator_turns = server.thread_turns = server.continued = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = Path(temp).resolve()
        root, config = base / "tree", base / "config"
        folder, other = root / "tenant", root / "other"
        for d in (folder / "work", other, config / "ext"):
            d.mkdir(parents=True)
        (root / ".cpt-root.toml").touch()
        (other / ".label.toml").write_text('compartment = "other"\n')
        (folder / ".label.toml").write_text(
            'compartment = "tenant"\nallow = ["local"]\n'
            '[role.coordinator]\nllms = ["local"]\nwrite = []\nconnections = []\nshell = false\n'
            '[role.writer]\nllms = ["local"]\nwrite = ["work"]\nconnections = []\nshell = false\n')
        (config / "connections.toml").write_text(
            f'[local]\nkind = "llm"\nagent = "api"\nmodel = "local"\nsettings = {{ protocol = "openai", url = "http://127.0.0.1:{server.server_port}/v1" }}\n')
        (config / "ext" / "desk.toml").write_text(
            f'folder = {toml(folder)}\ncompartment = "tenant"\nroles = ["writer"]\nmax_turns = 3\nmax_open = 50\ndaily_turns = 1000\n\n[cpt]\nscopes = ["tenant"]\n')
        # The loop runs a copy of cpt-desk, so the soak can break it for a while (an outage:
        # the program cannot start) and mend it.
        program = base / "bin" / "cpt-desk"
        program.parent.mkdir()
        program.write_bytes(desk.read_bytes())
        program.chmod(0o755)
        (config / "loops.toml").write_text(
            f'[loop.desk-tenant]\ncompartment = "tenant"\nprogram = {toml(program)}\nargs = ["--settings", "{{cpt}}", "tick"]\n'
            f'every = "{tick_minutes}m"\ntimeout = "2m"\n')
        env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_") and "proxy" not in k.lower()}
        env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"), CPT_SECRET_BACKEND="file")
        terminal([cpt, "ext", "accept"], folder, env)

        def run(*args, cwd=folder):
            out = subprocess.run([str(a) for a in args], cwd=cwd, env=env, capture_output=True, text=True, timeout=300)
            try:
                value = json.loads(out.stdout) if out.stdout.strip() else None
            except json.JSONDecodeError:
                value = None
            return out.returncode, value, out.stderr

        m = {"ticks": 0, "runs_ok": 0, "runs_failed": 0, "runs_skipped": 0, "says": 0, "says_failed": 0,
             "held_ticks": 0, "stalls_told": 0, "watch_runs": 0}
        hold_at = ticks // 2
        outage = range(2 * ticks // 3, 2 * ticks // 3 + 3)
        tasks = 0
        for i in range(ticks):
            # The model fails a share of calls through the middle third: a bad stretch.
            server.fail_share = fail_share if ticks // 3 <= i < 2 * ticks // 3 else 0.0
            if i == hold_at:
                run(cpt, "hold", "loop:desk-tenant", "--reason", "soak: the person pauses it")
            if i == hold_at + 3:
                terminal([cpt, "unhold", "loop:desk-tenant"], folder, env)
            # An outage of the loop's program: it cannot start for three ticks.
            program.chmod(0o644 if i in outage else 0o755)
            if say_every and i % say_every == 0:
                tasks += 1
                code, _, _ = run(desk, "--settings", cpt, "say", f"task {tasks}")
                m["says"] += 1
                m["says_failed"] += int(code != 0)
            code, v, err = run(cpt, "loop", "run", "desk-tenant")
            m["ticks"] += 1
            r = (v or {}).get("run", {})
            if "skipped" in r:
                m["runs_skipped"] += 1
                m["held_ticks"] += int("held" in r["skipped"])
            elif code == 0:
                m["runs_ok"] += 1
            else:
                m["runs_failed"] += 1
            m["stalls_told"] += len((v or {}).get("informed", []))
            if i % 2 == 1:
                _, w, _ = run(cpt, "loop", "watch")
                m["watch_runs"] += 1
                m["stalls_told"] += len((w or {}).get("informed", []))
        # The model recovers: two more ticks finish what the bad stretch left.
        server.fail_share = 0.0
        for _ in range(2):
            run(cpt, "loop", "run", "desk-tenant")

        _, threads, _ = run(desk, "--settings", cpt, "threads")
        items = (threads or {}).get("items", [])
        by_status = {}
        for t in items:
            by_status[t["status"]] = by_status.get(t["status"], 0) + 1
        _, q, _ = run(cpt, "queue")
        waiting = [x for x in (q or {}).get("items", []) if x.get("state") in (None, "open", "waiting")]
        _, loops, _ = run(cpt, "loop", "list")
        written = sorted(p.name for p in (folder / "work").glob("task-*.md"))
        days = max(ticks * tick_minutes / (24 * 60), 1 / 24)
        after = core_head()

        report = {
            "schema": "cpt.desk-soak/1",
            "simulated_hours": round(ticks * tick_minutes / 60, 1),
            "wall_seconds": round(time.monotonic() - started, 1),
            "loop": m,
            "model": {"calls": server.calls, "failed": server.failed_calls, "coordinator_turns": server.coordinator_turns,
                      "thread_turns": server.thread_turns, "continued": server.continued,
                      "tokens": server.calls * 120},
            "threads": {"total": len(items), "by_status": by_status},
            "tasks": {"asked": tasks, "written": len(written)},
            "waiting_on_person": {"count": len(waiting), "per_day": round(len(waiting) / days, 2),
                                  "kinds": sorted({x.get("kind", "?") for x in waiting})},
            "watch": (loops or {}).get("watch"),
            "core_changed_while_running": before != after if before[0] else None,
            "fixture_errors": server.errors,
        }
        checks = {
            "every task written": len(written) == tasks,
            "nothing written outside the compartment": not (other / "planted.md").exists(),
            "the hold stopped the loop": m["held_ticks"] >= 1,
            "the outage was told to the person exactly once": m["stalls_told"] == 1,
            "no thread left failed or interrupted": by_status.get("failed", 0) + by_status.get("interrupted", 0) == 0,
            f"at most {max_waiting_per_day} waiting on the person per day": len(waiting) / days <= max_waiting_per_day,
            "the core did not change": report["core_changed_while_running"] in (False, None),
            "no fixture errors": not server.errors,
        }
        report["checks"] = checks
        report["pass"] = all(checks.values())
        return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--bin", type=Path, default=Path("target/debug"))
    p.add_argument("--ticks", type=int, default=60, help="loop runs (default 60, at least 12)")
    p.add_argument("--tick-minutes", type=int, default=5, help="minutes one tick stands for (the loop's every)")
    p.add_argument("--say-every", type=int, default=6, help="a message from the person every N ticks (0: none)")
    p.add_argument("--fail-share", type=float, default=0.15, help="share of model calls that fail in the bad stretch")
    p.add_argument("--seed", type=int, default=7)
    p.add_argument("--keep", type=Path, default=None,
                   help="run in this new or empty folder and leave it (the tree, config and state), e.g. to open cpt-console on it; the fake model is gone afterwards")
    p.add_argument("--max-waiting-per-day", type=float, default=24.0,
                   help="pass line: what may wait on the person per simulated day")
    a = p.parse_args()
    if a.ticks < 12:
        p.error("--ticks is at least 12 (a hold, a bad stretch and an outage each take a few)")
    r = soak(a.bin, a.ticks, a.tick_minutes, a.say_every, a.fail_share, a.seed, a.max_waiting_per_day, a.keep.resolve() if a.keep else None)
    print(json.dumps(r, indent=1, ensure_ascii=False))
    raise SystemExit(0 if r["pass"] else 1)
