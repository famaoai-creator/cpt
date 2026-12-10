import concurrent.futures
import datetime as dt
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

KIT = Path(__file__).resolve().parents[3] / "kits" / "scheduled-intake"
PROGRAM = KIT / "bin" / "scheduled-intake.py"
SPEC = importlib.util.spec_from_file_location("scheduled_intake", PROGRAM)
SCHED = importlib.util.module_from_spec(SPEC)
sys.path.insert(0, str(PROGRAM.parent))
try:
    SPEC.loader.exec_module(SCHED)
finally:
    sys.path.pop(0)


def minute(value):
    return int(dt.datetime.fromisoformat(value).timestamp()) // 60


def schedule(cron="* * * * *", zone="UTC", downtime="catchup"):
    return SCHED.Schedule({
        "name": "example", "source": "scheduled", "cron": cron,
        "timezone": zone, "downtime": downtime,
    })


class ScheduledIntakeTest(unittest.TestCase):
    def test_cron_fields_and_either_day_rule(self):
        entry = schedule("0,30 9-17/2 1 * 1")
        for value in ("2026-06-08T09:30+00:00", "2026-07-01T11:00+00:00"):
            self.assertIsNotNone(entry.at(minute(value)))
        for value in ("2026-06-08T10:30+00:00", "2026-07-02T11:00+00:00"):
            self.assertIsNone(entry.at(minute(value)))
        stepped_day = schedule("0 9 */2 * 1")
        self.assertIsNotNone(stepped_day.at(minute("2026-06-01T09:00+00:00")))
        self.assertIsNone(stepped_day.at(minute("2026-06-08T09:00+00:00")))
        self.assertIsNone(stepped_day.at(minute("2026-06-09T09:00+00:00")))
        for invalid in ("0 9 * *", "@weekly", "*/0 9 * * *", "0 24 * * *", "0 9 * * 8"):
            with self.assertRaises(ValueError):
                schedule(invalid)
        with self.assertRaises(ValueError):
            schedule(zone="localtime")

    def test_timezone_gap_and_fold(self):
        tokyo = schedule("0 9 * * 1", "Asia/Tokyo")
        self.assertIsNotNone(tokyo.at(minute("2026-06-08T00:00+00:00")))
        eastern = schedule("30 1 * * *", "America/New_York")
        first = eastern.at(minute("2026-11-01T05:30+00:00"))
        second = eastern.at(minute("2026-11-01T06:30+00:00"))
        self.assertEqual(first[1].hour, second[1].hour)
        self.assertNotEqual(first[1].utcoffset(), second[1].utcoffset())
        gap = schedule("30 2 * * *", "America/New_York")
        self.assertFalse(any(gap.at(value) for value in range(
            minute("2026-03-08T00:00+00:00"), minute("2026-03-09T00:00+00:00")
        )))

    def test_first_tick_catchup_skip_and_cleanup(self):
        start = minute("2026-06-08T12:00+00:00")
        for policy, expected in (("catchup", 3), ("skip", 1)):
            with self.subTest(policy=policy), tempfile.TemporaryDirectory() as raw:
                scope = Path(raw)
                entry = schedule(downtime=policy)
                with sqlite3.connect(":memory:") as db:
                    first = SCHED.tick(db, scope, "example", scope, entry, start)
                    self.assertEqual(len(first["published"]), 1)
                    self.assertEqual(len(SCHED.tick(db, scope, "example", scope, entry, start + 3)["published"]), expected)
                    for event in scope.glob("*.json"):
                        event.unlink()
                    self.assertEqual(SCHED.tick(db, scope, "example", scope, entry, start + 3)["published"], [])
                    self.assertEqual(SCHED.tick(db, scope, "example", scope, entry, start + 1)["published"], [])
                    with self.assertRaisesRegex(ValueError, "new definition name"):
                        SCHED.tick(db, scope, "example", scope, schedule("0 * * * *"), start + 4)

    def test_concurrent_ticks_and_interrupted_commit(self):
        start = minute("2026-06-08T12:00+00:00")
        with tempfile.TemporaryDirectory() as raw:
            scope = Path(raw)
            state = scope / "cursor.sqlite"
            entry = schedule()

            def run():
                with sqlite3.connect(state, timeout=5) as db:
                    return SCHED.tick(db, scope, "example", scope, entry, start)

            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                outcomes = list(pool.map(lambda _: run(), range(2)))
            self.assertEqual(sum(len(outcome["published"]) for outcome in outcomes), 1)
            with sqlite3.connect(state) as db:
                # Simulate publishing a complete file just before the cursor transaction was lost.
                db.execute("DELETE FROM schedule_cursor")
            self.assertEqual(len(run()["already_present"]), 1)
            event = next(scope.glob("*.json"))
            event.write_text("different")
            with sqlite3.connect(state) as db:
                db.execute("DELETE FROM schedule_cursor")
            with self.assertRaisesRegex(ValueError, "different contents"):
                run()
            self.assertEqual(event.read_text(), "different")

    def test_large_catchup_leaves_unprocessed_minutes_for_next_tick(self):
        start = minute("2026-06-08T12:00+00:00")
        with tempfile.TemporaryDirectory() as raw, sqlite3.connect(":memory:") as db:
            scope = Path(raw)
            entry = schedule("0 12 * * *")
            SCHED.tick(db, scope, "example", scope, entry, start)
            later = start + 3 * SCHED.MINUTES_PER_BATCH
            for expected_more in (True, True, False):
                result = SCHED.tick(db, scope, "example", scope, entry, later)
                self.assertEqual(len(result["published"]), 1)
                self.assertEqual(result["more"], expected_more)

    @unittest.skipUnless(os.getenv("CPT_TEST_BIN"), "set CPT_TEST_BIN to test the real CLI")
    def test_normal_entrypoint_opens_work_through_cpt_drop_intake(self):
        cpt = Path(os.environ["CPT_TEST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as raw:
            base = Path(raw).resolve()
            root = base / "tree"
            scope = root / "team"
            definitions = scope / "defs" / "cpt.cron-schedule" / "1"
            definitions.mkdir(parents=True)
            (root / ".cpt-root.toml").write_text("")
            request_label = (KIT / "kit.toml").read_text().split('label = """', 1)[1].split('"""', 1)[0]
            (scope / ".label.toml").write_text('compartment = "team"\n' + request_label)
            (definitions / "example.toml").write_text(
                'schema = "cpt.cron-schedule/1"\nname = "example"\nsource = "scheduled"\n'
                'cron = "* * * * *"\ntimezone = "Asia/Tokyo"\ndowntime = "skip"\n'
            )
            env = dict(os.environ, CPT_CONFIG_DIR=str(base / "config"), CPT_STATE_DIR=str(base / "state"))
            for key in ("CPT_SESSION", "CPT_RUN", "CPT_ROLE", "CPT_ROOT", "CPT_AGENT_HOME"):
                env.pop(key, None)

            def call(args):
                result = subprocess.run(args, cwd=scope, env=env, capture_output=True, text=True, check=False)
                self.assertEqual(result.returncode, 0, result.stderr)
                return json.loads(result.stdout)

            call([cpt, "kit", "check", KIT])
            call([cpt, "kit", "install", KIT])
            installed = base / "config" / "kits" / "scheduled-intake" / "bin" / PROGRAM.name
            command = [sys.executable, "-B", installed, cpt, scope, base / "cursor.sqlite", "example"]
            label = scope / ".label.toml"
            original = label.read_text()
            label.write_text(original.replace('first = "emit"', 'first = "baseline"'))
            denied = subprocess.run(command, cwd=scope, env=env, capture_output=True, text=True)
            self.assertEqual(denied.returncode, 2)
            self.assertIn("poll team/scheduled once", denied.stderr)
            self.assertFalse((base / "cursor.sqlite").exists())
            label.write_text(original)
            report = call(command)
            self.assertEqual(len(report["published"]), 1)
            first = report["published"][0]
            poll = call([cpt, "intake", "poll", "--no-run"])
            self.assertEqual(poll["sources"][0]["works"], ["team:w1"])
            work = call([cpt, "work", "show", "w1"])
            self.assertIn(first, work["goal"])
            self.assertEqual(call([cpt, "intake", "poll", "--no-run"])["sources"][0]["works"], [])
            self.assertNotIn(first, call(command)["published"])


if __name__ == "__main__":
    unittest.main()
