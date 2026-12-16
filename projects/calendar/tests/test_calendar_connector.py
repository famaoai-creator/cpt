import importlib.util
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest


def load():
    path = Path(__file__).parents[1] / "bin" / "cpt-calendar-mcp.py"
    spec = importlib.util.spec_from_file_location("calendar_connector", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class CalendarConnectorTest(unittest.TestCase):
    def setUp(self):
        self.mod = load()

    def test_invalid_bearer_is_rejected_without_echoing_it(self):
        self.mod.TOKEN = "private-value\n"
        with self.assertRaises(ValueError) as error:
            self.mod.http_json("https://example.invalid/")
        self.assertNotIn("private-value", str(error.exception))
        self.assertIn("TOKEN", str(error.exception))

    def fixture(self, events):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "events.json"
        path.write_text(json.dumps({"events": events}), encoding="utf-8")
        old_transport, old_fixture = self.mod.TRANSPORT, self.mod.FIXTURE
        self.mod.TRANSPORT = "fixture"
        self.mod.FIXTURE = str(path)
        self.addCleanup(setattr, self.mod, "TRANSPORT", old_transport)
        self.addCleanup(setattr, self.mod, "FIXTURE", old_fixture)

    def test_fixture_normalizes_google_shape_and_windows(self):
        start = 1765962000  # 2025-12-17T09:00:00Z
        end = 1765965600    # 2025-12-17T10:00:00Z
        self.fixture([
            {
                "id": "a",
                "calendarId": "primary",
                "summary": "Before",
                "start": {"dateTime": "2025-12-17T09:00:00Z"},
                "end": {"dateTime": "2025-12-17T10:00:00Z"},
                "status": "confirmed",
            },
            {
                "id": "b",
                "calendarId": "primary",
                "summary": "Inside",
                "start": {"dateTime": "2025-12-17T11:00:00Z"},
                "end": {"dateTime": "2025-12-17T12:00:00Z"},
                "status": "confirmed",
            },
        ])
        answer = self.mod.list_events({"calendar_id": "primary", "time_min": start, "time_max": end, "limit": 10})
        events = answer["events"]
        self.assertEqual([event["id"] for event in events], ["a"])
        self.assertEqual(events[0]["title"], "Before")
        self.assertTrue(events[0]["confirmed"])
        self.assertEqual(events[0]["start_unix"], start)

    def test_fixture_get_rejects_cancelled_and_unknown(self):
        self.fixture([
            {"id": "gone", "calendar_id": "primary", "start_unix": 1, "end_unix": 2, "status": "cancelled"},
            {"id": "kept", "calendar_id": "primary", "start_unix": 1, "end_unix": 2, "confirmed": True},
        ])
        gone = self.mod.get_event({"calendar_id": "primary", "event_id": "gone"})["events"][0]
        self.assertFalse(gone["confirmed"])
        with self.assertRaisesRegex(ValueError, "event not found"):
            self.mod.get_event({"calendar_id": "primary", "event_id": "missing"})
        self.assertEqual(self.mod.get_event({"calendar_id": "primary", "event_id": "kept"})["events"][0]["id"], "kept")


    def test_microsoft_nested_people_and_timezone_are_normalized(self):
        self.fixture([
            {
                "id": "tz",
                "start": {"dateTime": "2025-12-17T18:00:00.0000000", "timeZone": "Asia/Tokyo"},
                "end": {"dateTime": "2025-12-17T19:00:00", "timeZone": "Asia/Tokyo"},
                "organizer": {"emailAddress": {"address": "owner@example.com"}},
                "attendees": [{"emailAddress": {"address": "guest@example.com"}}],
            }
        ])
        event = self.mod.get_event({"calendar_id": "primary", "event_id": "tz"})["events"][0]
        self.assertEqual(event["start_unix"], 1765962000)  # 2025-12-17T09:00:00Z
        self.assertEqual(event["organizer"], "owner@example.com")
        self.assertEqual(event["attendees"], ["guest@example.com"])



    def test_unconfirmed_events_do_not_trigger_meeting_capture(self):
        for extra in ({"showAs": "tentative"}, {"responseStatus": {"response": "declined"}},
                      {"attendees": [{"self": True, "responseStatus": "declined"}]},
                      {"confirmed": "false"}, {"status": "confirmed", "isCancelled": True}):
            with self.subTest(extra=extra):
                event = self.mod.normalize_event({"id": "x", "start_unix": 1, "end_unix": 2, **extra}, "primary")
                self.assertFalse(event["confirmed"])

    def test_microsoft_cancelled_event_is_not_confirmed(self):
        event = self.mod.normalize_event({"id": "x", "start_unix": 1, "end_unix": 2, "isCancelled": True}, "primary")
        self.assertFalse(event["confirmed"])

    def test_mcp_stdio_initialize_list_and_call(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "events.json"
        path.write_text(json.dumps({"events": [{"id": "a", "calendar_id": "primary", "start_unix": 1, "end_unix": 2, "confirmed": True}]}), encoding="utf-8")
        env = dict(**{k: v for k, v in __import__("os").environ.items()}, CALENDAR_TRANSPORT="fixture", CALENDAR_FIXTURE=str(path))
        proc = subprocess.Popen(
            [sys.executable, str(Path(__file__).parents[1] / "bin" / "cpt-calendar-mcp.py")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
        )
        requests = chr(10).join([
            json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_events", "arguments": {"calendar_id": "primary", "time_min": 0, "time_max": 3}}}),
        ]) + chr(10)
        out, err = proc.communicate(requests.encode(), timeout=10)
        self.assertEqual(proc.returncode, 0, err.decode())
        rows = [json.loads(line) for line in out.decode().splitlines()]
        self.assertEqual(rows[0]["result"]["protocolVersion"], "2025-06-18")
        self.assertEqual(len(rows[1]["result"]["tools"]), 2)
        events = rows[2]["result"]["structuredContent"]["events"]
        self.assertEqual([event["id"] for event in events], ["a"])


    def test_advertised_tools_have_no_write_verbs(self):
        names = [tool["name"] for tool in self.mod.TOOLS]
        self.assertEqual(names, ["list_events", "get_event"])
        forbidden = ("create", "update", "delete", "send", "rsvp", "respond", "move")
        self.assertFalse([name for name in names for verb in forbidden if verb in name])


if __name__ == "__main__":
    unittest.main()
