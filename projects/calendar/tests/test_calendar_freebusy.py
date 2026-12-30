import datetime as dt
import importlib.util
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import Mock

BIN = (Path(__file__).parents[1] / "bin").resolve()
sys.path.insert(0, str(BIN))


def load(name, filename):
    path = BIN / filename
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def tokyo(text):
    return int(dt.datetime.fromisoformat(text + ":00+09:00").timestamp())


def terminal_run(argv, cwd, env, timeout=20):
    import errno
    import pty

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execve(argv[0], [str(a) for a in argv], env)
    finished = False
    deadline = time.monotonic() + timeout
    chunks = []
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
                raise AssertionError(f"command timed out: {argv}")
            try:
                data = os.read(fd, 8192)
                if not data:
                    break
                chunks.append(data)
            except OSError as exc:
                if exc.errno == errno.EIO:
                    break
                raise
        while time.monotonic() < deadline:
            reaped, status = os.waitpid(pid, os.WNOHANG)
            if reaped:
                finished = True
                output = b"".join(chunks).decode("utf-8", "replace")
                if not os.WIFEXITED(status) or os.WEXITSTATUS(status) != 0:
                    raise AssertionError(f"command failed ({status}): {argv}\n{output}")
                return output
            time.sleep(0.02)
        raise AssertionError(f"command did not exit: {argv}")
    finally:
        os.close(fd)
        if not finished:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


class CalendarFreebusyTest(unittest.TestCase):
    def setUp(self):
        self.mod = load("calendar_freebusy", "cpt-calendar-freebusy.py")

    def test_settings_scope_and_validation(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "freebusy.json"
            client = Mock()

            # Out-of-scope compartment refused.
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(output), "compartments": ["self", "company-b"]},
                "scopes": ["self", "company-a"],
            })
            with self.assertRaisesRegex(ValueError, "outside"):
                self.mod.read_settings(client)

            # Without compartments, restricts to scopes.
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(output)},
                "scopes": ["self", "company-a"],
            })
            self.assertEqual(self.mod.read_settings(client)["compartments"], ["self", "company-a"])

            # Wildcard allows tree-wide (None) or explicit subset.
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(output)},
                "scopes": ["*"],
            })
            self.assertIsNone(self.mod.read_settings(client)["compartments"])

            # Unknown key rejected.
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(output), "bogus": True},
                "scopes": ["*"],
            })
            with self.assertRaisesRegex(ValueError, "unknown key"):
                self.mod.read_settings(client)

            # Invalid round_minutes rejected.
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(output), "round_minutes": 10},
                "scopes": ["*"],
            })
            with self.assertRaisesRegex(ValueError, "round_minutes"):
                self.mod.read_settings(client)

            # Common compartment rejected.
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(output), "compartments": ["common"]},
                "scopes": ["*"],
            })
            with self.assertRaisesRegex(ValueError, "invalid compartment"):
                self.mod.read_settings(client)

            # Symlink output rejected.
            target = Path(tmp) / "real.json"
            target.write_text("{}", encoding="utf-8")
            link = Path(tmp) / "link.json"
            link.symlink_to(target)
            client.call.return_value = Mock(held=True, value={
                "settings": {"output": str(link)},
                "scopes": ["*"],
            })
            with self.assertRaisesRegex(ValueError, "symlink"):
                self.mod.read_settings(client)

            # DEL / C1 control characters rejected in calendar_id.
            for bad_id in ("cal\x7fid", "cal\x85id"):
                with self.subTest(bad_id=bad_id):
                    client.call.return_value = Mock(held=True, value={
                        "settings": {"output": str(output), "calendar_id": bad_id},
                        "scopes": ["*"],
                    })
                    with self.assertRaisesRegex(ValueError, "control"):
                        self.mod.read_settings(client)

    def test_session_caller_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = root / "fake-cpt"
            exe.write_text(f"""#!{sys.executable}
import json, sys
if sys.argv[1:] == ['caller']:
    print(json.dumps({{'schema': 'cpt.caller/1', 'session': 'sess-1'}}))
else:
    raise SystemExit(2)
""", encoding="utf-8")
            exe.chmod(0o755)
            with self.assertRaisesRegex(ValueError, "outside CPT sessions"):
                self.mod.run_freebusy(str(exe), str(root))

    def test_projection_filters_merges_and_strips_metadata(self):
        t0 = tokyo("2026-10-13T00:00")
        t_end = tokyo("2026-10-20T00:00")
        items = [
            {
                "id": "e1", "compartment": "self", "kind": "event", "state": "open",
                "title": "SECRET_DENTIST", "note": "PRIVATE_NOTE", "refs": ["work:w1"],
                "by": "person", "source": "person", "all_day": False,
                "start": "2026-10-13T10:00+09:00", "start_unix": tokyo("2026-10-13T10:00"),
                "end": "2026-10-13T11:00+09:00", "end_unix": tokyo("2026-10-13T11:00"),
            },
            {
                "id": "e2", "compartment": "company-a", "kind": "event", "state": "open",
                "title": "SECRET_BOARD_A", "all_day": False,
                "start": "2026-10-13T10:30+09:00", "start_unix": tokyo("2026-10-13T10:30"),
                "end": "2026-10-13T12:00+09:00", "end_unix": tokyo("2026-10-13T12:00"),
            },
            {
                "id": "e3", "compartment": "company-b", "kind": "event", "state": "open",
                "title": "SECRET_NO_END_B", "all_day": False,
                "start": "2026-10-14T14:00+09:00", "start_unix": tokyo("2026-10-14T14:00"),
            },
            {
                "id": "d1", "compartment": "company-a", "kind": "due", "state": "open",
                "title": "DUE_SHOULD_SKIP", "all_day": False,
                "start": "2026-10-13T13:00+09:00", "start_unix": tokyo("2026-10-13T13:00"),
                "end_unix": tokyo("2026-10-13T14:00"),
            },
            {
                "id": "r1", "compartment": "company-a", "kind": "reminder", "state": "open",
                "title": "REMINDER_SKIP", "all_day": False,
                "start": "2026-10-13T15:00+09:00", "start_unix": tokyo("2026-10-13T15:00"),
            },
            {
                "id": "x1", "compartment": "company-a", "kind": "expires", "state": "open",
                "title": "EXPIRES_SKIP", "all_day": True, "start": "2026-10-16",
            },
            {
                "id": "done1", "compartment": "company-b", "kind": "event", "state": "done",
                "title": "DONE_SKIP", "all_day": False,
                "start": "2026-10-14T10:00+09:00", "start_unix": tokyo("2026-10-14T10:00"),
                "end_unix": tokyo("2026-10-14T11:00"),
            },
            {
                "id": "can1", "compartment": "company-b", "kind": "event", "state": "cancelled",
                "title": "CANCELLED_SKIP", "all_day": False,
                "start": "2026-10-14T11:00+09:00", "start_unix": tokyo("2026-10-14T11:00"),
                "end_unix": tokyo("2026-10-14T12:00"),
            },
            {
                "id": "ad1", "compartment": "self", "kind": "event", "state": "open",
                "title": "SECRET_HOLIDAY", "all_day": True,
                "start": "2026-10-15", "end": "2026-10-15",
            },
        ]
        proposals = [
            {
                "id": "p1", "compartment": "company-b", "kind": "event", "action": "add",
                "title": "SECRET_PROPOSAL_ADD",
                "start": "2026-10-14T10:00+09:00", "end": "2026-10-14T11:00+09:00",
            },
            {
                "id": "p2", "compartment": "company-a", "kind": "event", "action": "change",
                "title": "SECRET_PROPOSAL_CHG",
                "start": "2026-10-14T10:30+09:00", "end": "2026-10-14T11:30+09:00",
            },
            {
                "id": "p3", "compartment": "company-a", "kind": "event", "action": "cancel",
                "title": "CANCEL_PROP_SKIP",
                "start": "2026-10-14T15:00+09:00", "end": "2026-10-14T16:00+09:00",
            },
        ]

        res = self.mod.project_freebusy(
            items, proposals, "primary", t0, t_end,
            include_proposals=True, include_all_day=True, default_duration_minutes=45,
        )
        self.assertEqual(res["source_events"], 4)
        self.assertEqual(res["source_proposals"], 2)
        all_day = [e for e in res["events"] if "start" in e]
        timed = [e for e in res["events"] if "start" not in e]
        self.assertEqual(len(all_day), 1)
        self.assertEqual(all_day[0]["start"]["date"], "2026-10-15")
        self.assertEqual(all_day[0]["end"]["date"], "2026-10-16")
        self.assertEqual(
            [(e["start_unix"], e["end_unix"]) for e in timed],
            [
                (tokyo("2026-10-13T10:00"), tokyo("2026-10-13T12:00")),
                (tokyo("2026-10-14T10:00"), tokyo("2026-10-14T11:30")),
                (tokyo("2026-10-14T14:00"), tokyo("2026-10-14T14:45")),
            ],
        )

        # Verify zero leakage of titles, notes, refs, or compartment names.
        raw = json.dumps(res["events"])
        for secret in (
            "SECRET_", "PRIVATE_NOTE", "work:w1", "self", "company-a", "company-b",
            "DUE_SHOULD_SKIP", "REMINDER_SKIP", "EXPIRES_SKIP", "DONE_SKIP", "CANCELLED_SKIP",
            "CANCEL_PROP_SKIP",
        ):
            self.assertNotIn(secret, raw)

        # Option toggles.
        no_props = self.mod.project_freebusy(items, proposals, "primary", t0, t_end, include_proposals=False, include_all_day=False)
        self.assertEqual(no_props["source_proposals"], 0)
        self.assertEqual([e for e in no_props["events"] if "start" in e], [])

    def test_buffer_and_rounding(self):
        t0 = tokyo("2026-10-13T00:00")
        t_end = tokyo("2026-10-14T00:00")
        items = [
            {
                "compartment": "company-a", "kind": "event", "state": "open", "all_day": False,
                "start": "2026-10-13T10:07+09:00", "start_unix": tokyo("2026-10-13T10:07"),
                "end_unix": tokyo("2026-10-13T10:42"),
            }
        ]
        res = self.mod.project_freebusy(
            items, [], "primary", t0, t_end,
            extra_busy_buffer_minutes=10, round_minutes=15,
        )
        # 10:07 - 10m = 09:57 -> floor 15m = 09:45; 10:42 + 10m = 10:52 -> ceil 15m = 11:00
        self.assertEqual(len(res["events"]), 1)
        self.assertEqual(res["events"][0]["start_unix"], tokyo("2026-10-13T09:45"))
        self.assertEqual(res["events"][0]["end_unix"], tokyo("2026-10-13T11:00"))

    def test_end_to_end_with_calendar_mcp_freebusy_mode(self):
        t0 = tokyo("2026-10-13T09:00")
        t_end = tokyo("2026-10-17T00:00")
        items = [
            {"compartment": "self", "kind": "event", "state": "open", "all_day": False, "title": "PRIVATE_SELF", "start": "2026-10-13T10:00+09:00", "start_unix": tokyo("2026-10-13T10:00"), "end_unix": tokyo("2026-10-13T12:00")},
            {"compartment": "company-a", "kind": "event", "state": "open", "all_day": True, "title": "OFFSITE_A", "start": "2026-10-14", "end": "2026-10-14"},
            {"compartment": "company-b", "kind": "event", "state": "open", "all_day": False, "title": "BOARD_B", "start": "2026-10-15T10:00+09:00", "start_unix": tokyo("2026-10-15T10:00"), "end_unix": tokyo("2026-10-15T11:00")},
        ]
        projected = self.mod.project_freebusy(items, [], "primary", t0, t_end)
        with tempfile.TemporaryDirectory() as tmp:
            fixture_path = Path(tmp) / "freebusy.json"
            fixture_path.write_text(json.dumps({
                "schema": "cpt.calendar-events/1",
                "provider": "agenda-freebusy",
                "calendar_id": "primary",
                "from_unix": t0 - 900,
                "to_unix": t_end + 900,
                "generated_at_unix": int(time.time()),
                "events": projected["events"],
            }), encoding="utf-8")
            env = dict(
                os.environ,
                CALENDAR_TRANSPORT="fixture",
                CALENDAR_FIXTURE=str(fixture_path),
                CALENDAR_MODE="freebusy",
                CALENDAR_MAX_AGE_SECONDS="900",
            )
            requests = "\n".join([
                json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
                json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_events", "arguments": {}}}),
                json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "find_free", "arguments": {"time_min": t0, "time_max": t_end, "time_zone": "Asia/Tokyo", "per_day": 1, "limit": 3}}}),
            ]) + "\n"
            proc = subprocess.Popen(
                [sys.executable, str(BIN / "cpt-calendar-mcp.py")],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
            )
            out, err = proc.communicate(requests.encode(), timeout=10)
            self.assertEqual(proc.returncode, 0, err.decode())
            rows = {row["id"]: row for row in (json.loads(line) for line in out.decode().splitlines())}
            self.assertEqual([t["name"] for t in rows[1]["result"]["tools"]], ["find_free"])
            self.assertEqual(rows[2]["error"]["code"], -32602)
            slots = [s["start"][:16] for s in rows[3]["result"]["structuredContent"]["slots"]]
            # Oct 13 10:00-12:00 busy (+15m buffer -> 12:30); Oct 14 all-day busy; Oct 15 10:00-11:00 busy (+15m -> 11:30); Oct 16 free at 10:00.
            self.assertEqual(slots, ["2026-10-13T12:30", "2026-10-15T11:30", "2026-10-16T10:00"])

    def test_real_cpt_end_to_end(self):
        if not hasattr(os, "fork"):
            self.skipTest("Unix PTY required")
        env_bin = os.environ.get("CPT_TEST_BIN")
        cpt_bin = Path(env_bin) if env_bin else Path(__file__).resolve().parents[3] / "target" / "debug" / "cpt"
        if not cpt_bin.is_file():
            self.skipTest(f"cpt binary not found at {cpt_bin}")

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            tree = base / "tree"
            config = base / "config"
            state = base / "state"
            out_file = base / "freebusy.json"
            for folder in (tree, config / "ext", state):
                folder.mkdir(parents=True, exist_ok=True)
            (tree / ".cpt-root.toml").write_text("", encoding="utf-8")
            env = {
                "PATH": os.environ.get("PATH", ""),
                "HOME": os.environ.get("HOME", str(base)),
                "CPT_CONFIG_DIR": str(config),
                "CPT_STATE_DIR": str(state),
            }

            for name, extra in [
                ("self", "personal = true\n"),
                ("company-a", ""),
                ("company-b", ""),
            ]:
                comp = tree / name
                comp.mkdir()
                (comp / ".label.toml").write_text(f'compartment = "{name}"\nallow = []\n{extra}', encoding="utf-8")

            # Use a fixed upcoming weekday window so find_free is deterministic.
            today = dt.datetime.now(dt.timezone(dt.timedelta(hours=9))).date()
            target_day = today + dt.timedelta(days=2)
            while target_day.weekday() >= 5:
                target_day += dt.timedelta(days=1)
            day_str = target_day.isoformat()

            for comp, title, start, end in [
                ("self", "PERSONAL_SECRET_CHECKUP", f"{day_str}T10:00+09:00", f"{day_str}T11:00+09:00"),
                ("company-a", "ALPHA_SECRET_BOARD", f"{day_str}T10:30+09:00", f"{day_str}T12:00+09:00"),
                ("company-b", "BETA_SECRET_SYNC", f"{day_str}T14:00+09:00", f"{day_str}T15:00+09:00"),
            ]:
                # Agenda setup is an operator action. The projection below
                # runs without a terminal, as it would in a scheduled job.
                terminal_run(
                    [cpt_bin, "agenda", "add", "--compartment", comp, "--kind", "event", "--title", title, "--at", start, "--end", end],
                    tree, env,
                )

            # A due item should NOT block meeting slots.
            terminal_run(
                [cpt_bin, "agenda", "add", "--compartment", "company-a", "--kind", "due", "--title", "ALPHA_DUE_SKIP", "--at", f"{day_str}T12:30+09:00"],
                tree, env,
            )

            (config / "ext" / "calendar-freebusy.toml").write_text(
                f'cpt.scopes = ["*"]\n\noutput = "{out_file}"\ncalendar_id = "primary"\nseconds_before = 3600\nseconds_after = 1209600\n',
                encoding="utf-8",
            )
            terminal_run([cpt_bin, "ext", "accept"], tree, env)

            run_proc = subprocess.run(
                [sys.executable, "-B", str(BIN / "cpt-calendar-freebusy.py"), str(cpt_bin), str(tree)],
                cwd=tree, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(run_proc.returncode, 0, run_proc.stderr + run_proc.stdout)
            summary = json.loads(run_proc.stdout)
            self.assertEqual(summary["schema"], "cpt.calendar-freebusy/1")
            self.assertEqual(summary["status"], "written")
            self.assertEqual(summary["compartments_count"], 3)
            self.assertEqual(summary["source_events"], 3)
            self.assertEqual(summary["busy_blocks"], 2)

            fixture_text = out_file.read_text(encoding="utf-8")
            for secret in ("PERSONAL_SECRET_CHECKUP", "ALPHA_SECRET_BOARD", "BETA_SECRET_SYNC", "ALPHA_DUE_SKIP", "self", "company-a", "company-b"):
                self.assertNotIn(secret, fixture_text)

            t_min = tokyo(f"{day_str}T09:00")
            t_max = tokyo(f"{day_str}T18:00")
            mcp_env = dict(
                os.environ,
                CALENDAR_TRANSPORT="fixture",
                CALENDAR_FIXTURE=str(out_file),
                CALENDAR_MODE="freebusy",
                CALENDAR_MAX_AGE_SECONDS="900",
            )
            req = json.dumps({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "find_free", "arguments": {"time_min": t_min, "time_max": t_max, "time_zone": "Asia/Tokyo", "per_day": 3, "limit": 3}},
            }) + "\n"
            mcp_proc = subprocess.Popen(
                [sys.executable, str(BIN / "cpt-calendar-mcp.py")],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=mcp_env,
            )
            out, err = mcp_proc.communicate(req.encode(), timeout=10)
            self.assertEqual(mcp_proc.returncode, 0, err.decode())
            slots = [s["start"][11:16] for s in json.loads(out.decode())["result"]["structuredContent"]["slots"]]
            # 10:00-12:00 merged busy (+15m -> 12:30), 14:00-15:00 busy (+15m -> 15:30), then 17:00-18:00 free.
            self.assertEqual(slots, ["12:30", "15:30", "17:00"])


if __name__ == "__main__":
    unittest.main()
