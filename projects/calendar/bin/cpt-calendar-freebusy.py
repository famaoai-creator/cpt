#!/usr/bin/env python3
"""Project cross-compartment CPT agendas into an anonymized Free/Busy fixture.

Usage: cpt-calendar-freebusy.py /absolute/path/to/cpt /path/to/tree-or-compartment

Operator settings in <config>/ext/calendar-freebusy.toml:

  cpt.scopes = ["*"]        # or explicit list e.g. ["self", "company-a", "company-b"]

  output = "/absolute/operator/freebusy.json"
  calendar_id = "primary"
  seconds_before = 3600
  seconds_after = 2592000
  # compartments = ["self", "company-a", "company-b"]  # optional
  include_proposals = true
  include_all_day = true
  default_duration_minutes = 60
  extra_busy_buffer_minutes = 0
  round_minutes = 0         # 0 | 5 | 15 | 30 | 60

Runs only as an operator outside CPT sessions. Reads `cpt agenda` and strips titles,
compartments, references, notes, and actors down to merged "Busy" intervals conforming
to `cpt.calendar-events/1`, suitable for `cpt-calendar-mcp.py` with
`CALENDAR_TRANSPORT=fixture` and `CALENDAR_MODE=freebusy`.
"""
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from cpt_client import Cpt, run  # noqa: E402

SCHEMA = "cpt.calendar-freebusy/1"
EVENTS_SCHEMA = "cpt.calendar-events/1"
MAX_SNAPSHOT = 256 * 1024
MAX_UNIX = 4102444800
ROUND_CHOICES = (0, 5, 15, 30, 60)
COMPARTMENT_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,62}$")
SETTINGS_KEYS = {
    "output",
    "calendar_id",
    "seconds_before",
    "seconds_after",
    "compartments",
    "include_proposals",
    "include_all_day",
    "default_duration_minutes",
    "extra_busy_buffer_minutes",
    "round_minutes",
}


def fail(message):
    raise ValueError(message)


def text(value, key, limit=300):
    if not isinstance(value, str) or not value or len(value) > limit or any(ord(c) < 32 or 0x7F <= ord(c) <= 0x9F for c in value):
        fail(f"{key} must be text of at most {limit} characters, without control characters")
    return value


def integer(value, key, low, high):
    if isinstance(value, bool) or not isinstance(value, int) or not low <= value <= high:
        fail(f"{key} must be {low}\u2013{high}")
    return value


def boolean(value, key):
    if not isinstance(value, bool):
        fail(f"{key} must be true or false")
    return value


def absolute(value, key):
    value = text(value, key, 1000)
    path = Path(value)
    if not path.is_absolute():
        fail(f"{key} must be an absolute path")
    if path.is_symlink():
        fail(f"{key} must not be a symlink")
    return path


def compartment_name(value, key):
    name = text(value, key, 63)
    if not COMPARTMENT_RE.fullmatch(name) or name == "common":
        fail(f"{key} contains an invalid compartment name {name!r}")
    return name


def rfc3339_utc(seconds):
    return dt.datetime.fromtimestamp(seconds, dt.timezone.utc).isoformat().replace("+00:00", "Z")


def parse_date(raw, key):
    if not isinstance(raw, str):
        fail(f"{key} must be YYYY-MM-DD")
    value = raw.strip()
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", value):
        fail(f"{key} must be YYYY-MM-DD")
    try:
        return dt.date.fromisoformat(value)
    except ValueError:
        fail(f"{key} is not a valid calendar date")


def parse_rfc3339(raw, key):
    if not isinstance(raw, str) or len(raw) > 64:
        fail(f"{key} must be RFC 3339 text with a time zone")
    value = raw.strip()
    value = re.sub(r"(\.\d{6})\d+", r"\1", value)
    if value.endswith("Z"):
        value = value[:-1] + "+00:00"
    try:
        parsed = dt.datetime.fromisoformat(value)
    except ValueError:
        fail(f"{key} must be RFC 3339 text with a time zone")
    if parsed.tzinfo is None:
        fail(f"{key} must include a time zone offset")
    seconds = int(parsed.timestamp())
    if not 0 <= seconds <= MAX_UNIX:
        fail(f"{key} is outside the supported Unix time range")
    return seconds


def date_to_utc_unix(day):
    return int(dt.datetime.combine(day, dt.time(), dt.timezone.utc).timestamp())


def read_settings(cpt):
    answer = cpt.call(["settings", "calendar-freebusy"], "cpt.settings/1", timeout=30)
    if not answer.held or not isinstance(answer.value.get("settings"), dict):
        fail("cpt did not return ext/calendar-freebusy.toml settings")
    scopes = answer.value.get("scopes")
    if not isinstance(scopes, list) or not scopes:
        fail("ext/calendar-freebusy.toml [cpt] scopes must be a non-empty list")
    parsed_scopes = []
    for entry in scopes:
        if entry == "*":
            parsed_scopes.append("*")
        else:
            parsed_scopes.append(compartment_name(entry, "scopes"))

    settings = answer.value["settings"]
    unknown = sorted(set(settings) - SETTINGS_KEYS)
    if unknown:
        fail(f"ext/calendar-freebusy.toml has unknown key {unknown[0]!r}")

    output = absolute(settings.get("output"), "output")
    if not output.parent.is_dir():
        fail("freebusy output folder does not exist")

    calendar_id = text(settings.get("calendar_id", "primary"), "calendar_id", 300)
    seconds_before = integer(settings.get("seconds_before", 3600), "seconds_before", 0, 31 * 86400)
    seconds_after = integer(settings.get("seconds_after", 30 * 86400), "seconds_after", 1, 90 * 86400)
    include_proposals = boolean(settings.get("include_proposals", True), "include_proposals")
    include_all_day = boolean(settings.get("include_all_day", True), "include_all_day")
    default_duration_minutes = integer(settings.get("default_duration_minutes", 60), "default_duration_minutes", 5, 720)
    extra_busy_buffer_minutes = integer(settings.get("extra_busy_buffer_minutes", 0), "extra_busy_buffer_minutes", 0, 120)
    round_minutes = integer(settings.get("round_minutes", 0), "round_minutes", 0, 60)
    if round_minutes not in ROUND_CHOICES:
        fail("round_minutes must be one of 0, 5, 15, 30, 60")

    configured = None
    if "compartments" in settings:
        raw_list = settings["compartments"]
        if not isinstance(raw_list, list) or not raw_list:
            fail("compartments must be a non-empty list of compartment names")
        seen = set()
        configured = []
        for entry in raw_list:
            name = compartment_name(entry, "compartments")
            if name in seen:
                fail(f"compartments contains duplicate {name!r}")
            seen.add(name)
            configured.append(name)

    if "*" in parsed_scopes:
        effective = configured
    else:
        allowed = set(parsed_scopes)
        if configured is None:
            seen = set()
            effective = []
            for name in parsed_scopes:
                if name not in seen:
                    seen.add(name)
                    effective.append(name)
        else:
            for name in configured:
                if name not in allowed:
                    fail(f"compartment {name!r} is outside ext/calendar-freebusy.toml [cpt] scopes")
            effective = configured

    return {
        "output": output,
        "calendar_id": calendar_id,
        "seconds_before": seconds_before,
        "seconds_after": seconds_after,
        "compartments": effective,
        "include_proposals": include_proposals,
        "include_all_day": include_all_day,
        "default_duration_minutes": default_duration_minutes,
        "extra_busy_buffer_minutes": extra_busy_buffer_minutes,
        "round_minutes": round_minutes,
    }


def merge_ranges(ranges):
    out = []
    for start, end in sorted(ranges):
        if out and start <= out[-1][1]:
            out[-1] = (out[-1][0], max(out[-1][1], end))
        else:
            out.append((start, end))
    return out


def all_day_span(start_raw, end_raw):
    start_date = parse_date(start_raw, "start")
    if end_raw is None or (isinstance(end_raw, str) and not end_raw.strip()):
        end_excl = start_date + dt.timedelta(days=1)
    else:
        # cpt agenda stores all-day end dates inclusively (see cpt_services::agenda::ends).
        end_excl = parse_date(end_raw, "end") + dt.timedelta(days=1)
    if end_excl <= start_date:
        fail("all-day event ends before it starts")
    return start_date, end_excl


def is_all_day_text(value):
    return isinstance(value, str) and len(value.strip()) == 10


def project_freebusy(
    items,
    proposals,
    calendar_id,
    from_unix,
    to_unix,
    include_proposals=True,
    include_all_day=True,
    default_duration_minutes=60,
    extra_busy_buffer_minutes=0,
    round_minutes=0,
    compartments=None,
):
    """Strip agenda items/proposals to anonymized merged Busy blocks."""
    allowed = set(compartments) if compartments is not None else None
    default_seconds = default_duration_minutes * 60
    buffer_seconds = extra_busy_buffer_minutes * 60
    step_seconds = round_minutes * 60

    timed = []
    all_day = []
    source_events = 0
    source_proposals = 0

    for item in items:
        if not isinstance(item, dict):
            fail("an agenda item is not an object")
        if item.get("kind") != "event" or item.get("state") != "open":
            continue
        if allowed is not None and item.get("compartment") not in allowed:
            continue
        start_raw = item.get("start")
        if item.get("all_day") is True or is_all_day_text(start_raw):
            if not include_all_day:
                continue
            start_date, end_excl = all_day_span(start_raw, item.get("end"))
            if date_to_utc_unix(end_excl) > from_unix and date_to_utc_unix(start_date) < to_unix:
                all_day.append((start_date, end_excl))
                source_events += 1
        else:
            start_u = integer(item.get("start_unix"), "event start_unix", 0, MAX_UNIX)
            end_raw = item.get("end_unix")
            if end_raw is None:
                end_u = min(MAX_UNIX, start_u + default_seconds)
            else:
                end_u = integer(end_raw, "event end_unix", 0, MAX_UNIX)
                if end_u <= start_u:
                    end_u = min(MAX_UNIX, start_u + default_seconds)
            if end_u > from_unix and start_u < to_unix and end_u > start_u:
                timed.append((start_u, end_u))
                source_events += 1

    if include_proposals:
        for prop in proposals:
            if not isinstance(prop, dict):
                fail("an agenda proposal is not an object")
            if prop.get("kind") != "event" or prop.get("action") not in ("add", "change"):
                continue
            if allowed is not None and prop.get("compartment") not in allowed:
                continue
            start_raw = prop.get("start")
            end_raw = prop.get("end")
            if is_all_day_text(start_raw):
                if not include_all_day:
                    continue
                start_date, end_excl = all_day_span(start_raw, end_raw)
                if date_to_utc_unix(end_excl) > from_unix and date_to_utc_unix(start_date) < to_unix:
                    all_day.append((start_date, end_excl))
                    source_proposals += 1
            else:
                start_u = parse_rfc3339(start_raw, "proposal start")
                if end_raw is None or (isinstance(end_raw, str) and not end_raw.strip()):
                    end_u = min(MAX_UNIX, start_u + default_seconds)
                else:
                    end_u = parse_rfc3339(end_raw, "proposal end")
                    if end_u <= start_u:
                        end_u = min(MAX_UNIX, start_u + default_seconds)
                if end_u > from_unix and start_u < to_unix and end_u > start_u:
                    timed.append((start_u, end_u))
                    source_proposals += 1

    padded_timed = []
    for start_u, end_u in timed:
        s = max(0, start_u - buffer_seconds)
        e = min(MAX_UNIX, end_u + buffer_seconds)
        if step_seconds > 0:
            s = (s // step_seconds) * step_seconds
            e = min(MAX_UNIX, ((e + step_seconds - 1) // step_seconds) * step_seconds)
        if e > s:
            padded_timed.append((s, e))

    merged_timed = merge_ranges(padded_timed)
    merged_all_day = merge_ranges(all_day)

    events = []
    for idx, (s_date, e_excl) in enumerate(merged_all_day, 1):
        events.append({
            "id": f"busy-allday-{idx:04d}",
            "calendar_id": calendar_id,
            "start": {"date": s_date.isoformat()},
            "end": {"date": e_excl.isoformat()},
            "start_unix": date_to_utc_unix(s_date),
            "end_unix": date_to_utc_unix(e_excl),
            "confirmed": True,
            "title": "Busy",
        })
    for idx, (start_u, end_u) in enumerate(merged_timed, 1):
        events.append({
            "id": f"busy-{idx:04d}",
            "calendar_id": calendar_id,
            "start_unix": start_u,
            "end_unix": end_u,
            "confirmed": True,
            "title": "Busy",
        })

    return {
        "events": events,
        "source_events": source_events,
        "source_proposals": source_proposals,
    }


def write_whole(path, data):
    folder = path.parent
    if not folder.is_dir():
        fail("freebusy output folder does not exist")
    if path.is_symlink():
        fail("output must not be a symlink")
    fd, tmp = tempfile.mkstemp(prefix=".calendar-freebusy-", suffix=".tmp", dir=str(folder))
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        if path.is_symlink():
            fail("output must not be a symlink")
        os.replace(tmp, path)
    except Exception:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def fetch_agenda(cpt, compartments, from_iso, to_iso):
    items = []
    proposals = []
    if compartments is None:
        answer = cpt.call(["agenda", "--from", from_iso, "--to", to_iso], "cpt.agenda/1", timeout=30)
        if not answer.held:
            fail("cpt agenda did not succeed")
        rows = answer.value.get("items")
        props = answer.value.get("proposals")
        if not isinstance(rows, list) or not isinstance(props, list):
            fail("cpt agenda returned malformed items or proposals")
        return rows, props
    for compartment in compartments:
        answer = cpt.call(
            ["agenda", "--compartment", compartment, "--from", from_iso, "--to", to_iso],
            "cpt.agenda/1",
            timeout=30,
        )
        if not answer.held:
            fail(f"cpt agenda failed for compartment {compartment!r}")
        rows = answer.value.get("items")
        props = answer.value.get("proposals")
        if not isinstance(rows, list) or not isinstance(props, list):
            fail(f"cpt agenda returned malformed items or proposals for compartment {compartment!r}")
        items.extend(rows)
        proposals.extend(props)
    return items, proposals


def run_freebusy(exe, target_dir):
    cpt_path = Path(exe)
    if not cpt_path.is_absolute():
        fail("the cpt executable must be an absolute path")
    folder = Path(target_dir).resolve(strict=True)
    base = Cpt(str(cpt_path), cwd=folder)

    caller = base.call(["caller"], "cpt.caller/1", timeout=30)
    if caller.value.get("session"):
        fail("run calendar freebusy as an operator, outside CPT sessions")

    settings = read_settings(base)
    now = int(time.time())
    from_unix = max(0, now - settings["seconds_before"])
    to_unix = min(MAX_UNIX, now + settings["seconds_after"])
    from_iso = rfc3339_utc(from_unix)
    to_iso = rfc3339_utc(to_unix)

    items, proposals = fetch_agenda(base, settings["compartments"], from_iso, to_iso)
    projected = project_freebusy(
        items,
        proposals,
        calendar_id=settings["calendar_id"],
        from_unix=from_unix,
        to_unix=to_unix,
        include_proposals=settings["include_proposals"],
        include_all_day=settings["include_all_day"],
        default_duration_minutes=settings["default_duration_minutes"],
        extra_busy_buffer_minutes=settings["extra_busy_buffer_minutes"],
        round_minutes=settings["round_minutes"],
        compartments=settings["compartments"],
    )

    fixture = {
        "schema": EVENTS_SCHEMA,
        "provider": "agenda-freebusy",
        "calendar_id": settings["calendar_id"],
        "from_unix": from_unix,
        "to_unix": to_unix,
        "generated_at_unix": now,
        "events": projected["events"],
    }
    data = (json.dumps(fixture, ensure_ascii=False, sort_keys=True) + "\n").encode("utf-8")
    if len(data) > MAX_SNAPSHOT:
        fail("freebusy fixture exceeds 256 KiB")
    write_whole(settings["output"], data)

    compartments_count = len(settings["compartments"]) if settings["compartments"] is not None else len({
        entry.get("compartment")
        for entry in items + proposals
        if isinstance(entry, dict) and isinstance(entry.get("compartment"), str) and entry.get("compartment")
    })

    return {
        "schema": SCHEMA,
        "status": "written",
        "calendar_id": settings["calendar_id"],
        "output": str(settings["output"]),
        "generated_at_unix": now,
        "from_unix": from_unix,
        "to_unix": to_unix,
        "compartments_count": compartments_count,
        "source_events": projected["source_events"],
        "source_proposals": projected["source_proposals"],
        "busy_blocks": len(projected["events"]),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def main():
    if len(sys.argv) != 3:
        raise ValueError("usage: cpt-calendar-freebusy.py /absolute/path/to/cpt /path/to/tree-or-compartment")
    out = run_freebusy(sys.argv[1], sys.argv[2])
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    run(main)
