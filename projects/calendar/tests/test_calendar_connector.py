import importlib.util
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest
import unittest.mock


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

    # 2026-10-13 is a Tuesday. Times below are in Tokyo.
    def tokyo(self, text):
        import datetime as dt
        return int(dt.datetime.fromisoformat(text + ":00+09:00").timestamp())

    def free(self, **more):
        args = {"time_min": self.tokyo("2026-10-13T09:00"), "time_max": self.tokyo("2026-10-20T00:00"), "time_zone": "Asia/Tokyo", **more}
        return [s["start"][:16] for s in self.mod.find_free(args)["slots"]]

    def test_find_free_keeps_out_of_what_is_taken(self):
        self.fixture([
            {"id": "a", "calendar_id": "primary", "start_unix": self.tokyo("2026-10-13T10:00"), "end_unix": self.tokyo("2026-10-13T11:00")},
            {"id": "maybe", "calendar_id": "primary", "start_unix": self.tokyo("2026-10-14T10:00"), "end_unix": self.tokyo("2026-10-14T12:00"), "status": "tentative"},
            {"id": "day", "start": {"date": "2026-10-15"}, "end": {"date": "2026-10-16"}},
            {"id": "birthday", "start": {"date": "2026-10-16"}, "end": {"date": "2026-10-17"}, "transparency": "transparent"},
        ])
        # 15 minutes are kept after the first; a tentative one takes its time; an all-day one takes
        # the Tokyo day; a free one takes nothing; the weekend is not offered.
        self.assertEqual(self.free(), ["2026-10-13T11:30", "2026-10-14T12:30", "2026-10-16T10:00", "2026-10-19T10:00"])
        self.assertEqual(self.free(skip_dates=["2026-10-19"], limit=2), ["2026-10-13T11:30", "2026-10-14T12:30"])
        self.assertEqual(self.free(per_day=2, limit=2, buffer_minutes=0), ["2026-10-13T11:00", "2026-10-13T12:00"])
        self.assertEqual(self.free(minutes=600), [])
        for bad in ({"time_zone": "Nowhere/Land"}, {"minutes": 1}, {"skip_dates": ["soon"]}, {"from_hour": 18, "to_hour": 10}):
            with self.assertRaises(ValueError):
                self.free(**bad)

    def test_find_free_refuses_an_answer_that_is_not_whole(self):
        old = self.mod.TRANSPORT
        self.addCleanup(setattr, self.mod, "TRANSPORT", old)
        self.mod.TRANSPORT = "google"
        self.mod.http_json = lambda url, body=None: {"items": [], "nextPageToken": "more"}
        with self.assertRaisesRegex(ValueError, "fewer days"):
            self.free()

    def new(self, **more):
        return {"title": "Kickoff", "start_unix": self.tokyo("2026-10-13T14:00"), "end_unix": self.tokyo("2026-10-13T15:00"), "time_zone": "Asia/Tokyo", "online": True, **more}

    def test_create_event_is_off_until_the_operator_turns_it_on(self):
        self.fixture([])
        with self.assertRaisesRegex(ValueError, "read only"):
            self.mod.create_event(self.new())
        with unittest.mock.patch.dict("os.environ", {"CALENDAR_WRITE": "create"}):
            self.assertEqual([t["name"] for t in load().TOOLS][-1], "create_event")

    def test_create_event_makes_one_and_never_on_a_taken_time(self):
        self.fixture([])
        self.mod.WRITE = "create"
        made = self.mod.create_event(self.new())["events"][0]
        self.assertTrue(made["join_url"].startswith("https://meet.google.com/"))
        self.assertEqual(self.mod.create_event(self.new())["events"][0]["id"], made["id"])
        self.assertEqual(len(self.mod.fixture_events()), 1)
        with self.assertRaisesRegex(ValueError, "taken"):
            self.mod.create_event(self.new(title="Another"))
        with self.assertRaisesRegex(ValueError, "nobody is invited"):
            self.mod.create_event(self.new(attendees=["a@example.com"]))

    def test_google_and_microsoft_are_asked_without_guests(self):
        self.mod.WRITE = "create"
        self.addCleanup(setattr, self.mod, "TRANSPORT", self.mod.TRANSPORT)
        for transport in ("google", "microsoft"):
            asked = []
            def answer(url, body=None):
                if body is None:
                    if transport == "google" and "?" not in url:
                        raise self.mod.Refused(404)
                    return {}
                asked.append((url, body))
                return {"id": "x", "start_unix": 1, "end_unix": 2, "hangoutLink": "https://meet.google.com/abc"}
            self.mod.TRANSPORT, self.mod.http_json = transport, answer
            self.assertEqual(self.mod.create_event(self.new())["events"][0]["join_url"], "https://meet.google.com/abc")
            (url, body), = asked
            self.assertNotIn("attendees", body)
            self.assertIn("sendUpdates=none" if transport == "google" else "graph.microsoft.com/v1.0/me/events", url)

    def test_join_link_comes_from_the_provider_or_a_known_host(self):
        link = self.mod.join_link
        self.assertEqual(link({"onlineMeeting": {"joinUrl": "https://teams.microsoft.com/l/1"}}), "https://teams.microsoft.com/l/1")
        self.assertEqual(link({"description": "Join: https://us02web.zoom.us/j/1?pwd=a b"}), "https://us02web.zoom.us/j/1?pwd=a")
        for raw in ({"description": "https://evil.example/zoom.us/"}, {"hangoutLink": "https://meet.google.com@evil.example/"}, {"hangoutLink": "http://meet.google.com/a"}, {"join_url": "https://a.example/\nx"}):
            self.assertIsNone(link(raw), raw)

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
        self.assertEqual(len(rows[1]["result"]["tools"]), 3)
        events = rows[2]["result"]["structuredContent"]["events"]
        self.assertEqual([event["id"] for event in events], ["a"])


    def test_advertised_tools_have_no_write_verbs(self):
        names = [tool["name"] for tool in self.mod.TOOLS]
        self.assertEqual(names, ["list_events", "get_event", "find_free"])
        forbidden = ("create", "update", "delete", "send", "rsvp", "respond", "move")
        self.assertFalse([name for name in names for verb in forbidden if verb in name])


if __name__ == "__main__":
    unittest.main()
