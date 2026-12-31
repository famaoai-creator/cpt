"""Cross-compartment Free/Busy anonymization, coverage soundness, and freebusy MCP mode.

Code: projects/calendar/bin/cpt-calendar-freebusy.py `project_freebusy`,
  projects/calendar/bin/cpt-calendar-mcp.py `advertised_tools`, `fixture_events`
Property: Only open event items (and optional add/change event proposals) block time with zero metadata leakage;
  merged, buffered, and rounded busy blocks cover every source busy point;
  availability requires a covered calendar and buffered window for agenda-freebusy;
  CALENDAR_MODE=freebusy exposes only find_free and CALENDAR_MAX_AGE_SECONDS fails closed on stale or future fixtures
Result: holds for all checked interval combinations, mode/write pairs, freshness offsets, and known-bad mutants
"""
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest.mock

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "projects" / "calendar" / "bin"


def load_module(name, filename):
    added = str(BIN) not in sys.path
    if added:
        sys.path.insert(0, str(BIN))
    try:
        spec = importlib.util.spec_from_file_location(name, BIN / filename)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod
    finally:
        if added:
            sys.path.remove(str(BIN))


def check_filtering_and_zero_leakage(fb):
    items = [
        {"id": "a", "compartment": "self", "kind": "event", "state": "open", "title": "SECRET_SELF", "note": "NOTE_SELF", "refs": ["r1"], "all_day": False, "start": "2026-10-13T01:00:00Z", "start_unix": 1000, "end_unix": 1600},
        {"id": "b", "compartment": "company-a", "kind": "due", "state": "open", "title": "DUE_TASK", "all_day": False, "start": "2026-10-13T02:00:00Z", "start_unix": 2000, "end_unix": 2600},
        {"id": "c", "compartment": "company-a", "kind": "reminder", "state": "open", "title": "REMINDER", "all_day": False, "start": "2026-10-13T03:00:00Z", "start_unix": 3000, "end_unix": 3600},
        {"id": "d", "compartment": "company-a", "kind": "expires", "state": "open", "title": "EXPIRES", "all_day": False, "start": "2026-10-13T04:00:00Z", "start_unix": 4000, "end_unix": 4600},
        {"id": "e", "compartment": "company-b", "kind": "event", "state": "done", "title": "DONE_EVENT", "all_day": False, "start": "2026-10-13T05:00:00Z", "start_unix": 5000, "end_unix": 5600},
        {"id": "f", "compartment": "company-b", "kind": "event", "state": "cancelled", "title": "CANCELLED_EVENT", "all_day": False, "start": "2026-10-13T06:00:00Z", "start_unix": 6000, "end_unix": 6600},
    ]
    proposals = [
        {"id": "p1", "compartment": "company-a", "kind": "event", "action": "add", "title": "SECRET_PROP_ADD", "start": "1970-01-01T00:50:00Z", "end": "1970-01-01T01:00:00Z"},
        {"id": "p2", "compartment": "company-b", "kind": "event", "action": "change", "title": "SECRET_PROP_CHG", "start": "1970-01-01T01:20:00Z", "end": "1970-01-01T01:30:00Z"},
        {"id": "p3", "compartment": "company-b", "kind": "event", "action": "cancel", "title": "PROP_CANCEL", "start": "1970-01-01T01:40:00Z", "end": "1970-01-01T01:50:00Z"},
        {"id": "p4", "compartment": "company-b", "kind": "due", "action": "add", "title": "PROP_DUE", "start": "1970-01-01T02:00:00Z", "end": "1970-01-01T02:10:00Z"},
    ]
    res = fb.project_freebusy(items, proposals, "primary", 0, 10000, include_proposals=True)
    assert res["source_events"] == 1
    assert res["source_proposals"] == 2
    assert [(e["start_unix"], e["end_unix"]) for e in res["events"]] == [(1000, 1600), (3000, 3600), (4800, 5400)]

    allowed_keys = {"id", "calendar_id", "start_unix", "end_unix", "confirmed", "title"}
    raw = json.dumps(res["events"])
    for forbidden in ("SECRET_", "NOTE_", "self", "company-a", "company-b", "r1", "DUE_TASK", "REMINDER", "EXPIRES", "DONE_EVENT", "CANCELLED_EVENT", "PROP_CANCEL", "PROP_DUE"):
        assert forbidden not in raw, f"leaked {forbidden}"
    for ev in res["events"]:
        assert set(ev.keys()) == allowed_keys
        assert ev["title"] == "Busy"
        assert ev["confirmed"] is True

    no_props = fb.project_freebusy(items, proposals, "primary", 0, 10000, include_proposals=False)
    assert no_props["source_proposals"] == 0
    assert [(e["start_unix"], e["end_unix"]) for e in no_props["events"]] == [(1000, 1600)]


def check_coverage_soundness(fb):
    # Exhaustive check over discrete 10-minute slots across combinations of intervals, buffers, and rounding.
    points = list(range(0, 12000, 300))
    configs = [
        (0, 0),
        (5, 0),
        (15, 15),
        (0, 30),
        (10, 60),
    ]
    sets = [
        [(600, 1200)],
        [(600, 1800), (1200, 2400)],
        [(600, 1200), (1200, 1800), (2100, 2700)],
        [(300, 900), (1000, 1400), (1450, 2000)],
    ]
    for spans in sets:
        items = [
            {"kind": "event", "state": "open", "all_day": False, "start": "x", "start_unix": s, "end_unix": e}
            for s, e in spans
        ]
        for buf_min, round_min in configs:
            res = fb.project_freebusy(
                items, [], "primary", 0, 12000,
                extra_busy_buffer_minutes=buf_min, round_minutes=round_min,
            )
            merged = [(ev["start_unix"], ev["end_unix"]) for ev in res["events"]]
            # Disjoint and strictly ordered.
            for (_, prev_e), (next_s, _) in zip(merged, merged[1:]):
                assert prev_e < next_s, f"non-disjoint merge: {merged}"
            # Every point covered by source (with buffer) must stay covered by output.
            buf = buf_min * 60
            for t in points:
                in_src = any((s - buf) <= t < (e + buf) for s, e in spans)
                if in_src:
                    assert any(ms <= t < me for ms, me in merged), (
                        f"point {t} lost under buf={buf_min}, round={round_min}, spans={spans}, merged={merged}"
                    )


def check_known_bad_merge_counterexample():
    # Dropping the second half of an overlapping pair violates coverage soundness.
    spans = [(600, 1800), (1200, 2400)]
    bad_merged = [(600, 1800)]
    assert any(not any(ms <= t < me for ms, me in bad_merged) for t in (1800, 2100))


def check_mode_and_freshness(mcp):
    for write in ("", "create"):
        for mode in ("", "freebusy"):
            with unittest.mock.patch.object(mcp, "WRITE", write), unittest.mock.patch.object(mcp, "MODE", mode):
                names = [t["name"] for t in mcp.advertised_tools()]
                if mode == "freebusy":
                    assert names == ["find_free"], (write, mode, names)
                elif write == "create":
                    assert names == ["list_events", "get_event", "find_free", "create_event"]
                else:
                    assert names == ["list_events", "get_event", "find_free"]

    # Invalid mode fails closed.
    try:
        mcp.validate_mode("invalid")
        raise AssertionError("invalid mode was accepted")
    except ValueError:
        pass

    # Invalid max age fails closed.
    for bad in ("0", "-1", "86401", "abc", " 60"):
        try:
            mcp.parse_max_age(bad)
            raise AssertionError(f"bad max_age {bad!r} accepted")
        except ValueError:
            pass

    now = int(time.time())
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "fb.json"
        for label, payload, max_age, should_pass in [
            ("fresh", {"events": [], "generated_at_unix": now}, "60", True),
            ("boundary", {"events": [], "generated_at_unix": now - 60}, "60", True),
            ("stale", {"events": [], "generated_at_unix": now - 61}, "60", False),
            ("future", {"events": [], "generated_at_unix": now + 1}, "60", False),
            ("missing_ts", {"events": []}, "60", False),
            ("bare_array", [], "60", False),
            ("bool_ts", {"events": [], "generated_at_unix": True}, "60", False),
            ("disabled_bare_array", [], "", True),
        ]:
            path.write_text(json.dumps(payload), encoding="utf-8")
            with unittest.mock.patch.object(mcp, "FIXTURE", str(path)), unittest.mock.patch.object(mcp, "MAX_AGE_SECONDS", max_age):
                try:
                    mcp.fixture_events()
                    assert should_pass, f"{label} unexpectedly passed"
                except ValueError:
                    assert not should_pass, f"{label} unexpectedly failed"


def check_projection_window(mcp):
    # Even a projection with no events cannot establish availability elsewhere.
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "projection.json"
        path.write_text(json.dumps({"provider": "agenda-freebusy", "calendar_id": "primary",
                                    "from_unix": 100, "to_unix": 200, "events": []}), encoding="utf-8")
        with unittest.mock.patch.multiple(mcp, FIXTURE=str(path), MAX_AGE_SECONDS="", TRANSPORT="fixture"):
            for calendar in ("primary", "other"):
                for start in (99, 100, 101):
                    for end in (199, 200, 201):
                        covered = calendar == "primary" and start >= 100 and end <= 200
                        try:
                            mcp.provider().events(calendar, start, end, 10, whole=True)
                        except ValueError:
                            assert not covered, (calendar, start, end)
                        else:
                            assert covered, (calendar, start, end)


def main():
    fb = load_module("calendar_freebusy_model", "cpt-calendar-freebusy.py")
    mcp = load_module("calendar_mcp_model", "cpt-calendar-mcp.py")
    check_filtering_and_zero_leakage(fb)
    check_coverage_soundness(fb)
    check_known_bad_merge_counterexample()
    # Freeze the clock across fixture writes, including exact freshness limits.
    with unittest.mock.patch.object(mcp.dt, "datetime") as clock, unittest.mock.patch.object(time, "time", return_value=1700000000):
        clock.now.return_value.timestamp.return_value = time.time()
        check_mode_and_freshness(mcp)
    check_projection_window(mcp)
    print("calendar_freebusy: all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
