import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import time
import unittest

sys.path.insert(0, str((Path(__file__).parents[1] / "bin").resolve()))


def load():
    path = Path(__file__).parents[1] / "bin" / "cpt-calendar-snapshot.py"
    spec = importlib.util.spec_from_file_location("calendar_snapshot", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class CalendarSnapshotTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def test_settings_refuse_other_compartments(self):
        from unittest.mock import Mock
        client = Mock()
        client.call.return_value.value = {"settings": {}, "scopes": ["company-b"]}
        with self.assertRaisesRegex(ValueError, "scopes"):
            self.mod.read_settings(client, "company-a")

    def fake_cpt(self, root, compartment, output, events, outcome="ok", generated=None):
        exe = root / "fake-cpt"
        generated = int(time.time()) if generated is None else generated
        settings = repr({
            "connection": "calendar",
            "calendar_id": "primary",
            "output": str(output),
            "seconds_before": 60,
            "seconds_after": 120,
            "limit": 10,
        })
        exe.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ['caller']:
    print(json.dumps({'schema': 'cpt.caller/1', 'owner': 'you'}))
elif args == ['which', '.']:
    print(json.dumps({'schema': 'cpt.which/1', 'compartment': 'company-a', 'label_dir': LABEL}))
elif args == ['settings', 'calendar']:
    print(json.dumps({'schema': 'cpt.settings/1', 'settings': SETTINGS, 'scopes': ['company-a']}))
elif args[:2] == ['act', 'read']:
    assert args[2] == 'company-a'
    assert 'calendar:list_events' in args
    assert '--ext' in args and 'calendar' in args
    raw = args[args.index('--args') + 1]
    arguments = json.loads(raw)
    assert arguments['calendar_id'] == 'primary' and arguments['limit'] == 10
    values = {'schema': 'cpt.calendar-events/1', 'provider': 'fixture', 'generated_at_unix': GENERATED, 'events': EVENTS}
    ok = OUTCOME == 'ok'
    print(json.dumps({'schema': 'cpt.act-read/1', 'compartment': 'company-a', 'tool': 'calendar:list_events', 'outcome': OUTCOME, 'values': values if ok else None, 'error': None if ok else 'filtered'}))
    raise SystemExit(0 if ok else 1)
else:
    print(json.dumps({'schema': 'cpt.error/1', 'kind': 'error', 'message': 'unexpected ' + repr(args)}), file=sys.stderr)
    raise SystemExit(2)
""".replace("SETTINGS", settings).replace("EVENTS", repr(events)).replace("OUTCOME", repr(outcome)).replace("GENERATED", str(generated)).replace("LABEL", repr(str(compartment / ".label.toml"))), encoding="utf-8")
        exe.chmod(0o755)
        return exe

    def test_snapshot_is_written_through_act_read_with_fresh_generation_time(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            output = root / "calendar.json"
            now = int(time.time())
            exe = self.fake_cpt(root, compartment, output, [{"id": "a", "calendar_id": "primary", "start_unix": now, "end_unix": now + 60, "confirmed": True}], generated=now - 10)
            out = self.mod.snapshot(str(exe), str(compartment))
            self.assertEqual(out["status"], "written")
            self.assertEqual(out["events"], 1)
            value = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(value["schema"], "cpt.calendar-events/1")
            self.assertEqual(value["events"][0]["id"], "a")
            self.assertEqual(value["generated_at_unix"], now - 10)
            self.assertEqual(out["generated_at_unix"], now - 10)
            self.assertFalse((root / ".calendar-snapshot-tmp").exists())

    def test_filtered_read_does_not_write_or_replace_the_snapshot(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            output = root / "calendar.json"
            output.write_text('{"keep": true}\n', encoding="utf-8")
            exe = self.fake_cpt(root, compartment, output, [], outcome="filtered")
            out = self.mod.snapshot(str(exe), str(compartment))
            self.assertEqual(out["status"], "not-read")
            self.assertEqual(json.loads(output.read_text(encoding="utf-8")), {"keep": True})

    def test_future_generation_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "future"):
            self.mod.validate_events({"schema": "cpt.calendar-events/1", "generated_at_unix": 101, "events": []}, 10, 100)

    def test_stale_connector_generated_time_is_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            compartment = root / "company-a"
            compartment.mkdir()
            output = root / "calendar.json"
            now = int(time.time())
            exe = self.fake_cpt(root, compartment, output, [], generated=now - 1000)
            with self.assertRaisesRegex(ValueError, "stale or future"):
                self.mod.snapshot(str(exe), str(compartment))
            self.assertFalse(output.exists())

    def test_duplicate_event_ids_are_rejected_before_publication(self):
        now = int(time.time())
        events = [
            {"id": "same", "start_unix": now, "end_unix": now + 1, "confirmed": True},
            {"id": "same", "start_unix": now + 2, "end_unix": now + 3, "confirmed": True},
        ]
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.mod.validate_events({"schema": "cpt.calendar-events/1", "generated_at_unix": now, "events": events}, 10, now)


if __name__ == "__main__":
    unittest.main()
