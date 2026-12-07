#!/usr/bin/env python3
"""Read explicitly bound Google Calendar occurrences for CPT Playground."""

import json
from datetime import datetime
from pathlib import Path
import re
import subprocess
import sys
import time
from urllib.error import HTTPError, URLError
from urllib.parse import quote, urlencode
from urllib.request import HTTPRedirectHandler, Request, build_opener

MAX_BYTES = 256 * 1024
ENDPOINT = "https://www.googleapis.com/calendar/v3/calendars"
FIELDS = "id,status,start,end,endTimeUnspecified,recurrence,organizer(self),attendees(self,responseStatus)"


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def load_config(path):
    with path.open("rb") as file:
        data = file.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        raise ValueError("calendar bindings exceed 256 KiB")
    config = json.loads(data)
    command = config["tokenCommand"]
    bindings = config["bindings"]
    if (not isinstance(command, list) or not command
            or any(not isinstance(word, str) or not word for word in command)
            or not Path(command[0]).is_absolute()):
        raise ValueError("tokenCommand must be an argv array with an absolute executable")
    if not isinstance(bindings, list) or len(bindings) > 256:
        raise ValueError("bindings must be an array of at most 256 occurrences")
    ids = set()
    for binding in bindings:
        own, calendar, event = (binding[key] for key in ("id", "calendarId", "eventId"))
        if (not isinstance(own, str) or not re.fullmatch("[A-Za-z0-9_-]{1,64}", own)
                or not isinstance(calendar, str) or not re.fullmatch(r"[A-Za-z0-9@+._#-]{1,512}", calendar)
                or calendar in (".", "..")
                or not isinstance(event, str) or not re.fullmatch("[A-Za-z0-9_-]{1,1024}", event)
                or own in ids):
            raise ValueError("each binding needs a unique CPT ID, calendar ID and occurrence ID")
        ids.add(own)
    return command, bindings


def access_token(command):
    result = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, timeout=5, check=False)
    token = result.stdout.strip()
    if result.returncode or not re.fullmatch(rb"[A-Za-z0-9._~+/-]{1,8192}=*", token) or len(token) > 8192:
        raise ValueError("token command did not return an access token")
    return token.decode("ascii")


def fetch_event(opener, binding, token, timeout):
    calendar = quote(binding["calendarId"], safe="")
    event = quote(binding["eventId"], safe="")
    query = urlencode({"fields": FIELDS})
    request = Request(f"{ENDPOINT}/{calendar}/events/{event}?{query}",
                      headers={"Authorization": f"Bearer {token}"}, method="GET")
    try:
        with opener.open(request, timeout=timeout) as response:
            body = response.read(MAX_BYTES + 1)
    except HTTPError as error:
        if error.code in (404, 410):
            return None
        raise ValueError(f"Google Calendar returned HTTP {error.code}") from None
    except URLError:
        raise ValueError("Google Calendar was unreachable") from None
    if len(body) > MAX_BYTES:
        raise ValueError("Google Calendar response exceeds 256 KiB")
    raw = json.loads(body)
    if raw.get("id") != binding["eventId"]:
        raise ValueError("Google Calendar returned a different occurrence ID")
    return raw


def unix_time(value):
    if not isinstance(value, str) or "T" not in value:
        raise ValueError("calendar time is missing an RFC3339 date or offset")
    try:
        parsed = datetime.fromisoformat(value.removesuffix("Z") + ("+00:00" if value.endswith("Z") else ""))
    except ValueError:
        raise ValueError("calendar time is not a valid RFC3339 timestamp") from None
    if parsed.tzinfo is None:
        raise ValueError("calendar time is missing a timezone offset")
    return int(parsed.timestamp())


def occurrence(own, event):
    if (event is None or event.get("status") == "cancelled" or event.get("recurrence")
            or event.get("endTimeUnspecified")):
        return None
    start, end = event.get("start", {}), event.get("end", {})
    if "dateTime" not in start or "dateTime" not in end:
        return None
    start, end = unix_time(start["dateTime"]), unix_time(end["dateTime"])
    if not 0 < start < end:
        raise ValueError("invalid calendar occurrence range")
    attendees = [person for person in event.get("attendees", []) if person.get("self") is True]
    participating = (
        len(attendees) == 1 and attendees[0].get("responseStatus") == "accepted"
        if attendees else event.get("organizer", {}).get("self") is True
    )
    return {"id": own, "start_unix": start, "end_unix": end,
            "confirmed": event.get("status") == "confirmed" and participating}


def main():
    if len(sys.argv) != 2:
        raise ValueError("usage: google.py <calendar-bindings.json>")
    command, bindings = load_config(Path(sys.argv[1]))
    events = []
    deadline = time.monotonic() + 25
    if bindings:
        token = access_token(command)
        opener = build_opener(NoRedirect())
        for binding in bindings:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise ValueError("Google Calendar lookup timed out")
            raw = fetch_event(opener, binding, token, min(5, remaining))
            item = occurrence(binding["id"], raw)
            if item is not None:
                events.append(item)
    print(json.dumps({"schema": "cpt.meeting-calendar/1",
                      "generated_at_unix": int(time.time()), "events": events}))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, TypeError, KeyError, AttributeError, subprocess.TimeoutExpired) as error:
        # Unexpected decoder and OS errors can contain identifiers or filesystem paths.
        detail = str(error) if type(error) is ValueError else type(error).__name__
        print(f"CPT Google Calendar provider: {detail}", file=sys.stderr)
        sys.exit(1)
