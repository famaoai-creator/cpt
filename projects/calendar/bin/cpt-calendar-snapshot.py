#!/usr/bin/env python3
"""Write a fresh calendar snapshot through cpt-mediated connector reads.

Usage: cpt-calendar-snapshot.py /absolute/path/to/cpt /path/to/compartment

Operator settings in <config>/ext/calendar.toml:

  cpt.scopes = ["company-a"]

  connection = "calendar"
  calendar_id = "primary"
  output = "/absolute/operator/calendar.json"
  seconds_before = 3600
  seconds_after = 1209600
  limit = 100

The connector is reached only as cpt act read; this program never starts it and never sees
its token. The snapshot is written atomically and preserves the connector timestamp so meeting
can enforce its own freshness limit.
"""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from cpt_client import Cpt, run  # noqa: E402

SCHEMA = "cpt.calendar-snapshot/1"
EVENTS_SCHEMA = "cpt.calendar-events/1"
MAX_EVENTS = 100
MAX_SNAPSHOT = 256 * 1024


def fail(message):
    raise ValueError(message)


def text(value, key, limit=300):
    if not isinstance(value, str) or not value or len(value) > limit or any(ord(c) < 32 for c in value):
        fail(f"{key} must be text of at most {limit} characters, without control characters")
    return value


def integer(value, key, low, high):
    if isinstance(value, bool) or not isinstance(value, int) or not low <= value <= high:
        fail(f"{key} must be {low}–{high}")
    return value


def absolute(value, key):
    value = text(value, key, 1000)
    path = Path(value)
    if not path.is_absolute():
        fail(f"{key} must be an absolute path")
    return path


def read_settings(cpt, compartment):
    answer = cpt.call(["settings", "calendar"], "cpt.settings/1", timeout=30)
    if not answer.held or not isinstance(answer.value.get("settings"), dict):
        fail("cpt did not return ext/calendar.toml settings")
    scopes = answer.value.get("scopes")
    if not isinstance(scopes, list) or ("*" not in scopes and compartment not in scopes):
        fail("ext/calendar.toml [cpt] scopes does not include this compartment")
    settings = answer.value["settings"]
    keys = {"connection", "calendar_id", "output", "seconds_before", "seconds_after", "limit"}
    unknown = sorted(set(settings) - keys)
    if unknown:
        fail(f"ext/calendar.toml has unknown key {unknown[0]!r}")
    connection = text(settings.get("connection"), "connection", 100)
    if any(c.isspace() for c in connection) or ":" in connection:
        fail("connection must be one connections.toml connector name")
    return {
        "connection": connection,
        "calendar_id": text(settings.get("calendar_id", "primary"), "calendar_id", 300),
        "output": absolute(settings.get("output"), "output"),
        "seconds_before": integer(settings.get("seconds_before", 3600), "seconds_before", 0, 31 * 24 * 3600),
        "seconds_after": integer(settings.get("seconds_after", 14 * 24 * 3600), "seconds_after", 1, 31 * 24 * 3600),
        "limit": integer(settings.get("limit", MAX_EVENTS), "limit", 1, MAX_EVENTS),
    }


def validate_events(value, limit, now):
    if not isinstance(value, dict) or value.get("schema") != EVENTS_SCHEMA or not isinstance(value.get("events"), list):
        fail("calendar read did not answer cpt.calendar-events/1 structured content")
    generated = integer(value.get("generated_at_unix"), "calendar generated_at_unix", 0, 4102444800)
    if not now - 300 <= generated <= now:
        fail("calendar read answered stale or future-dated data")
    events = value["events"]
    if len(events) > limit:
        fail("calendar read returned more events than the configured limit")
    seen = set()
    for event in events:
        if not isinstance(event, dict):
            fail("a calendar event is not an object")
        event_id = text(event.get("id"), "event id", 300)
        if event_id in seen:
            fail("calendar read contains duplicate event IDs")
        seen.add(event_id)
        start = integer(event.get("start_unix"), "event start_unix", 0, 4102444800)
        end = integer(event.get("end_unix"), "event end_unix", 0, 4102444800)
        if end <= start:
            fail("an event ends before it starts")
        if not isinstance(event.get("confirmed"), bool):
            fail("event confirmed must be true or false")
    provider = value.get("provider", "")
    if provider is not None and not isinstance(provider, str):
        fail("calendar provider must be text")
    return {"schema": EVENTS_SCHEMA, "provider": provider or "", "generated_at_unix": generated, "events": events}


def write_whole(path, data):
    folder = path.parent
    if not folder.is_dir():
        fail("snapshot output folder does not exist")
    fd, tmp = tempfile.mkstemp(prefix=".calendar-snapshot-", suffix=".tmp", dir=str(folder))
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(tmp, path)
    except Exception:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def snapshot(exe, compartment_dir):
    cpt_path = Path(exe)
    if not cpt_path.is_absolute():
        fail("the cpt executable must be an absolute path")
    folder = Path(compartment_dir).resolve(strict=True)
    base = Cpt(str(cpt_path), cwd=folder)
    caller = base.call(["caller"], "cpt.caller/1", timeout=30)
    if caller.value.get("session"):
        fail("run calendar snapshot as an operator, outside CPT sessions")
    location = base.call(["which", "."], "cpt.which/1", timeout=30).value
    compartment = location.get("compartment")
    if not compartment:
        fail("the directory is not inside a CPT compartment")
    settings = read_settings(base, compartment)
    now = int(time.time())
    arguments = {
        "calendar_id": settings["calendar_id"],
        "time_min": now - settings["seconds_before"],
        "time_max": now + settings["seconds_after"],
        "limit": settings["limit"],
    }
    tool = settings["connection"] + ":list_events"
    answer = base.call(
        ["act", "read", compartment, "--tool", tool, "--args", json.dumps(arguments, ensure_ascii=False), "--ext", "calendar"],
        "cpt.act-read/1",
        4 * 1024 * 1024,
        timeout=90,
    )
    out = {
        "schema": SCHEMA,
        "compartment": compartment,
        "connection": settings["connection"],
        "calendar_id": settings["calendar_id"],
        "output": str(settings["output"]),
        "generated_at_unix": now,
        "events": 0,
    }
    if answer.value.get("compartment") != compartment or answer.value.get("tool") != tool:
        fail("cpt returned a read for another compartment or tool")
    if not answer.held or answer.value.get("outcome") != "ok":
        out.update({"status": "not-read", "error": answer.value.get("error") or "calendar read did not succeed"})
        return out
    fresh = validate_events(answer.value.get("values"), settings["limit"], int(time.time()))
    if any(event.get("calendar_id") != settings["calendar_id"] for event in fresh["events"]):
        fail("calendar read returned an event from another calendar")
    out["generated_at_unix"] = fresh["generated_at_unix"]
    data = (json.dumps(fresh, ensure_ascii=False, sort_keys=True) + "\n").encode("utf-8")
    if len(data) > MAX_SNAPSHOT:
        fail("fresh calendar snapshot exceeds 256 KiB")
    write_whole(settings["output"], data)
    out.update({"status": "written", "events": len(fresh["events"]), "sha256": hashlib.sha256(data).hexdigest()})
    return out


def main():
    if len(sys.argv) != 3:
        raise ValueError("usage: cpt-calendar-snapshot.py /absolute/path/to/cpt /path/to/compartment")
    out = snapshot(sys.argv[1], sys.argv[2])
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if out.get("status") != "written":
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
