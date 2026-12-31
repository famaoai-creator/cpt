#!/usr/bin/env python3
"""Publish clock occurrences into a CPT drop source from an operator-owned timer."""

import argparse
from contextlib import closing
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import tempfile
import time
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

sys.dont_write_bytecode = True
from cpt_client import Cpt, run  # noqa: E402


DEFINITION = "cpt.cron-schedule/1"
CURSOR_SCHEMA = "cpt.scheduled-intake-tick/1"
CPT_TIMEOUT = 30
UTC = dt.timezone.utc
MINUTES_PER_BATCH = 24 * 60
IDENTIFIER = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}\Z")
TERM = re.compile(r"(\*|[0-9]+(?:-[0-9]+)?)(?:/([0-9]+))?\Z", re.ASCII)


def cron_field(text, low, high):
    values = set()
    for term in text.split(","):
        match = TERM.fullmatch(term)
        if not match:
            raise ValueError(f"invalid cron field: {text!r}")
        interval, raw_step = match.groups()
        step = int(raw_step) if raw_step is not None else 1
        if interval == "*":
            start, end = low, high
        elif "-" in interval:
            start, end = map(int, interval.split("-"))
        else:
            start = end = int(interval)
            if raw_step is not None:
                raise ValueError(f"cron step requires * or a range: {term!r}")
        if not low <= start <= end <= high or not 1 <= step <= high - low + 1:
            raise ValueError(f"cron field outside {low}–{high}: {text!r}")
        values.update(range(start, end + 1, step))
    return values


class Schedule:
    def __init__(self, definition):
        self.name = definition.get("name")
        self.source = definition.get("source")
        self.downtime = definition.get("downtime")
        self.zone_name = definition.get("timezone")
        expression = definition.get("cron")
        if any(
            not isinstance(value, str) or not IDENTIFIER.fullmatch(value)
            for value in (self.name, self.source)
        ):
            raise ValueError("schedule name and source must use lowercase letters, digits, _ or -")
        if self.downtime not in ("catchup", "skip"):
            raise ValueError("downtime must be catchup or skip")
        if not isinstance(self.zone_name, str) or (
            self.zone_name != "UTC"
            and ("/" not in self.zone_name or self.zone_name.startswith(("posix/", "right/")))
        ):
            raise ValueError("timezone must be an explicit IANA zone, such as Asia/Tokyo or UTC")
        try:
            self.zone = ZoneInfo(self.zone_name)
        except (ZoneInfoNotFoundError, ValueError) as error:
            raise ValueError(f"timezone {self.zone_name!r} is unavailable in the IANA database") from error
        fields = expression.split() if isinstance(expression, str) else []
        if len(fields) != 5:
            raise ValueError("cron must contain five fields: minute hour day month weekday")
        self.minutes, self.hours, self.days, self.months, weekdays = (
            cron_field(field, low, high)
            for field, (low, high) in zip(fields, [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)])
        )
        self.weekdays = {day % 7 for day in weekdays}
        self.day_wildcard = fields[2].startswith("*") or fields[4].startswith("*")
        self.fingerprint = hashlib.sha256(
            json.dumps([fields, self.zone_name, self.source, self.downtime]).encode()
        ).hexdigest()

    def at(self, minute):
        utc = dt.datetime.fromtimestamp(minute * 60, UTC)
        local = utc.astimezone(self.zone)
        if local.minute not in self.minutes or local.hour not in self.hours or local.month not in self.months:
            return None
        day = local.day in self.days
        weekday = (local.weekday() + 1) % 7 in self.weekdays
        if not (day and weekday if self.day_wildcard else day or weekday):
            return None
        return utc, local


def cpt_json(executable, scope, schema, *args):
    answer = Cpt(str(executable), cwd=scope).call(list(args), schema, timeout=CPT_TIMEOUT)
    if not answer.held:
        raise ValueError(f"CPT refused {args[0]}")
    return answer.value


def checked_drop(cpt, scope, owner, source):
    status = cpt_json(cpt, scope, "cpt.intake-status/1", "intake", "status")
    path = scope / "inbox" / source
    row = next((item for item in status["items"]
                if item.get("compartment") == owner and item.get("source") == source), None)
    if not row or row.get("kind") != "drop" or Path(row["drop_into"]) != path:
        raise ValueError(f"configure [intake.{source}] as a drop source in {owner}")
    if not row.get("armed") or not row.get("recipes"):
        raise ValueError(f"{owner}/{source} needs an armed drop source with a recipe")
    if row.get("last_success") is None and row.get("first") != "emit":
        raise ValueError(f"poll {owner}/{source} once before publishing, or use first = \"emit\" with a CPT version that reports its first-poll policy")
    for directory in (path.parent, path):
        directory.mkdir(exist_ok=True)
        if not stat.S_ISDIR(directory.lstat().st_mode):
            raise ValueError(f"expected a plain drop directory: {directory}")
        sync_directory(directory.parent)
    return path


def sync_directory(path):
    if os.name == "posix":
        fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)


def publish(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".schedule-", delete=False) as file:
        temp = Path(file.name)
        try:
            file.write(data)
            file.flush()
            os.fsync(file.fileno())
            file.close()
            try:
                os.link(temp, path)
            except FileExistsError:
                meta = path.lstat()
                if not stat.S_ISREG(meta.st_mode) or meta.st_size != len(data) or path.read_bytes() != data:
                    raise ValueError(f"occurrence file exists with different contents: {path.name}")
                return False
            return True
        finally:
            temp.unlink()


def tick(db, scope, owner, drop, schedule, now):
    # Publish complete, stable files before committing the cursor. If the process stops
    # between them, the next tick checks the existing bytes before advancing again.
    with db:
        db.execute("BEGIN IMMEDIATE")
        db.execute(
            "CREATE TABLE IF NOT EXISTS schedule_cursor ("
            "scope TEXT NOT NULL, name TEXT NOT NULL, fingerprint TEXT NOT NULL, "
            "last_minute INTEGER NOT NULL, PRIMARY KEY (scope, name))"
        )
        key = (str(scope), schedule.name)
        previous = db.execute(
            "SELECT fingerprint, last_minute FROM schedule_cursor WHERE scope=? AND name=?", key
        ).fetchone()
        if previous and previous[0] != schedule.fingerprint:
            raise ValueError("schedule changed; use a new definition name for a new schedule")
        last = previous[1] if previous else now - 1
        begin = max(last + 1, now) if schedule.downtime == "skip" else last + 1
        end = min(now, begin + MINUTES_PER_BATCH - 1)
        published, present = [], []
        for minute in range(begin, end + 1):
            due = schedule.at(minute)
            if due is None:
                continue
            utc, local = due
            token = utc.strftime("%Y%m%dT%H%MZ")
            occurrence = f"{schedule.name}-{token}"
            name = f"{occurrence}.json"
            payload = {
                "schema": "cpt.scheduled-intake-occurrence/1",
                "occurrence": occurrence,
                "schedule": schedule.name,
                "compartment": owner,
                "source": schedule.source,
                "scheduled_at": utc.isoformat(),
                "local_time": local.isoformat(),
                "timezone": schedule.zone_name,
            }
            data = (json.dumps(payload, sort_keys=True) + "\n").encode()
            (published if publish(drop / name, data) else present).append(name)
        if published or present:
            sync_directory(drop)
        if end > last:
            db.execute(
                "INSERT INTO schedule_cursor VALUES (?, ?, ?, ?) "
                "ON CONFLICT(scope, name) DO UPDATE SET last_minute=excluded.last_minute",
                (*key, schedule.fingerprint, end),
            )
    return {"published": published, "already_present": present, "more": end < now}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cpt", type=Path, help="absolute path to cpt")
    parser.add_argument("compartment", type=Path, help="compartment directory")
    parser.add_argument("state", type=Path, help="operator-owned SQLite file outside managed trees")
    parser.add_argument("definition", help=f"name of the compartment's {DEFINITION} definition")
    args = parser.parse_args()
    if not args.cpt.is_absolute() or not IDENTIFIER.fullmatch(args.definition):
        raise ValueError("use an absolute CPT executable path and a valid definition name")
    os.umask(0o077)
    scope = args.compartment.resolve(strict=True)
    location = cpt_json(args.cpt, scope, "cpt.which/1", "which", ".")
    owner = location.get("compartment")
    if cpt_json(args.cpt, scope, "cpt.caller/1", "caller")["session"]:
        raise ValueError("run scheduled intake as an operator, outside CPT sessions")
    if not owner or Path(location["label_dir"]) != scope:
        raise ValueError("specify the root directory of a CPT compartment")
    state_parent = args.state.parent.resolve(strict=True)
    state = state_parent / args.state.name
    if state.is_symlink() or not cpt_json(args.cpt, scope, "cpt.which/1", "which", state_parent).get("unmanaged"):
        raise ValueError("keep the SQLite state in an operator-only directory outside managed trees")
    result = cpt_json(args.cpt, scope, "cpt.def-show/1", "def", "show", owner, DEFINITION, args.definition)
    definition = result["content"]
    if (
        result.get("error") or result.get("compartment") != owner or not isinstance(definition, dict)
        or definition.get("schema") != DEFINITION or definition.get("name") != args.definition
    ):
        raise ValueError(f"CPT did not return the requested {DEFINITION} definition")
    schedule = Schedule(definition)
    drop = checked_drop(args.cpt, scope, owner, schedule.source)
    with closing(sqlite3.connect(state, timeout=10)) as db:
        outcome = tick(db, scope, owner, drop, schedule, int(time.time()) // 60)
    print(json.dumps({"schema": CURSOR_SCHEMA, "compartment": owner, "schedule": schedule.name, **outcome}))


if __name__ == "__main__":
    run(main)
