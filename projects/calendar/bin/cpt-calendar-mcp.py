#!/usr/bin/env python3
"""Calendar connector (MCP stdio): fixture, Google Calendar, Microsoft Graph.

It reads events (cpt.calendar-events/1) and finds free times (cpt.calendar-free/1). Only when
the operator sets CALENDAR_WRITE=create does it also offer create_event, which puts one event
in the person's own calendar, with an online meeting if asked: it names no attendee, so nobody
is told, and it refuses a time that is taken. It never changes, deletes or answers an event.

Configuration (usually through cpt connections.toml env):
  CALENDAR_TRANSPORT       fixture | google | microsoft
  CALENDAR_FIXTURE         JSON file for fixture, with an events array
  CALENDAR_TOKEN           bearer token for google/microsoft (never printed)
  CALENDAR_WRITE           create: offer create_event (default: not offered)
  CALENDAR_MODE            freebusy: offer find_free only (default: empty)
  CALENDAR_MAX_AGE_SECONDS 1–86400: reject stale/future fixtures (default: empty)
"""
import hashlib
import datetime as dt
import json
import os
import re
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
try:
    from zoneinfo import ZoneInfo
except ImportError:  # Python before 3.9 is not supported by the connector's environments.
    ZoneInfo = None

MAX_BODY = 1024 * 1024
MAX_EVENTS = 100
MAX_MESSAGE = 1024 * 1024
SCHEMA = "cpt.calendar-events/1"
TRANSPORT = os.environ.get("CALENDAR_TRANSPORT", "fixture")
FIXTURE = os.environ.get("CALENDAR_FIXTURE", "")
TOKEN = os.environ.get("CALENDAR_TOKEN", "")
WRITE = os.environ.get("CALENDAR_WRITE", "")
MODE = os.environ.get("CALENDAR_MODE", "")
MAX_AGE_SECONDS = os.environ.get("CALENDAR_MAX_AGE_SECONDS", "")
# Where online meetings are joined. A link found in an event's words counts only on these.
MEETING_LINK = re.compile(r"https://(?:meet\.google\.com|teams\.microsoft\.com|teams\.live\.com|(?:[a-z0-9-]+\.)?zoom\.us|[a-z0-9-]+\.webex\.com)/[^\s<>\"'\\]{1,900}")

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

OPENER = urllib.request.build_opener(NoRedirect)

class Refused(ValueError):
    """The calendar service answered with an error status."""
    def __init__(self, code):
        super().__init__(f"calendar service answered HTTP {code}")
        self.code = code

def send(msg):
    sys.stdout.write(json.dumps(msg, ensure_ascii=False) + "\n")
    sys.stdout.flush()

def result(rid, value):
    send({"jsonrpc": "2.0", "id": rid, "result": value})

def error(rid, code, message):
    send({"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}})

def clean_text(value, field, limit=1000, required=False):
    if value is None:
        if required:
            raise ValueError(f"{field} is required")
        return None
    if not isinstance(value, str) or not value or len(value) > limit or any(ord(c) < 32 and c not in "\t" for c in value):
        raise ValueError(f"{field} must be text of at most {limit} characters, without control characters")
    return value

def unix_arg(args, name, default=None):
    value = args.get(name, default)
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= 4102444800:
        raise ValueError(f"{name} must be a Unix time in seconds")
    return value

def parse_time(value, zone=None):
    """Unix seconds from an integer, RFC3339 date-time, or an all-day ISO date.

    A provider date-time without an offset uses `zone` when the provider names one. Without
    a named zone it is treated as UTC rather than guessed in the connector host's timezone.
    """
    if isinstance(value, bool):
        raise ValueError("time must be a Unix time or RFC3339 text")
    if isinstance(value, int):
        if not 0 <= value <= 4102444800:
            raise ValueError("time is outside the supported range")
        return value
    if not isinstance(value, str) or len(value) > 64:
        raise ValueError("time must be a Unix time or RFC3339 text")
    # Graph emits seven fractional digits. Python 3.9 accepts only three or six.
    text = re.sub(r"(\.\d{6})\d+", r"\1", value)
    if len(text) == 10 and text[4] == "-" and text[7] == "-":
        return int(dt.datetime.fromisoformat(text).replace(tzinfo=dt.timezone.utc).timestamp())
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        parsed = dt.datetime.fromisoformat(text)
    except ValueError as exc:
        raise ValueError("time must be RFC3339") from exc
    if parsed.tzinfo is None:
        if zone and ZoneInfo is not None:
            try:
                parsed = parsed.replace(tzinfo=ZoneInfo(zone))
            except Exception:
                raise ValueError("provider named an unknown time zone") from None
        else:
            parsed = parsed.replace(tzinfo=dt.timezone.utc)
    return int(parsed.timestamp())

def normalize_event(raw, default_calendar):
    if not isinstance(raw, dict):
        raise ValueError("an event is an object")
    start = raw.get("start_unix")
    end = raw.get("end_unix")
    start_zone = raw["start"].get("timeZone") if isinstance(raw.get("start"), dict) else None
    end_zone = raw["end"].get("timeZone") if isinstance(raw.get("end"), dict) else None
    if start is None and isinstance(raw.get("start"), dict):
        start = raw["start"].get("dateTime") or raw["start"].get("date")
    if end is None and isinstance(raw.get("end"), dict):
        end = raw["end"].get("dateTime") or raw["end"].get("date")
    start = parse_time(start, start_zone if isinstance(start_zone, str) else None)
    end = parse_time(end, end_zone if isinstance(end_zone, str) else None)
    if end <= start:
        raise ValueError("event end must be after its start")
    event_id = clean_text(raw.get("id"), "event id", 300, True)
    response = raw.get("responseStatus")
    participation = response.get("response") if isinstance(response, dict) else None
    confirmed = (
        raw.get("status", "confirmed") == "confirmed"
        and raw.get("confirmed", True) is True
        and raw.get("isCancelled", False) is False
        and raw.get("showAs") != "tentative"
        and participation not in ("declined", "tentativelyAccepted", "notResponded")
    )
    out = {
        "id": event_id,
        "calendar_id": clean_text(raw.get("calendar_id") or raw.get("calendarId") or default_calendar, "calendar id", 300, True),
        "start_unix": start,
        "end_unix": end,
        "confirmed": confirmed,
    }
    for key, source, limit in [
        ("title", "title", 500), ("location", "location", 500), ("organizer", "organizer", 300),
        ("html_link", "htmlLink", 1000), ("body_preview", "bodyPreview", 1000),
    ]:
        value = raw.get(key, raw.get(source))
        if isinstance(value, str) and value:
            out[key] = clean_text(value, key, limit)
    if isinstance(raw.get("summary"), str) and "title" not in out:
        out["title"] = clean_text(raw["summary"], "summary", 500)
    link = join_link(raw)
    if link:
        out["join_url"] = link
    organizer = raw.get("organizer")
    if isinstance(organizer, dict):
        nested = organizer.get("emailAddress") if isinstance(organizer.get("emailAddress"), dict) else {}
        mail = organizer.get("email") or organizer.get("address") or nested.get("address") or organizer.get("name") or nested.get("name")
        if isinstance(mail, str) and mail:
            out["organizer"] = clean_text(mail, "organizer", 300)
    attendees = raw.get("attendees")
    if isinstance(attendees, list):
        # The local attendee can fall beyond the exported address limit.
        if any(isinstance(a, dict) and a.get("self") is True and a.get("responseStatus") in
               ("declined", "tentative", "needsAction") for a in attendees):
            out["confirmed"] = False
        values = []
        for item in attendees[:100]:
            if isinstance(item, dict):
                nested = item.get("emailAddress") if isinstance(item.get("emailAddress"), dict) else {}
                address = item.get("email") or item.get("address") or nested.get("address") or item.get("name") or nested.get("name")
                if isinstance(address, str) and address:
                    values.append(clean_text(address, "attendee", 300))
            elif isinstance(item, str) and item:
                values.append(clean_text(item, "attendee", 300))
        if values:
            out["attendees"] = values
    return out

def plain_link(value):
    """An https link as the provider gave it, or None: no user name in it, no control character."""
    if not isinstance(value, str) or not 9 <= len(value) <= 1000 or not re.fullmatch(r"https://[^\s<>\"'\\]+", value):
        return None
    try:
        parts = urllib.parse.urlsplit(value)
        return value if parts.hostname and "@" not in parts.netloc and value.isascii() else None
    except ValueError:
        return None

def join_link(raw):
    """Where the event's online meeting is joined: what the provider says, else a known link in its words."""
    said = [raw.get("join_url"), raw.get("hangoutLink")]
    conference = raw.get("conferenceData")
    if isinstance(conference, dict) and isinstance(conference.get("entryPoints"), list):
        said += [e.get("uri") for e in conference["entryPoints"][:20] if isinstance(e, dict) and e.get("entryPointType") == "video"]
    online = raw.get("onlineMeeting")
    if isinstance(online, dict):
        said.append(online.get("joinUrl"))
    said.append(raw.get("onlineMeetingUrl"))
    for value in said:
        if plain_link(value):
            return value
    place = raw.get("location")
    place = place.get("displayName") if isinstance(place, dict) else place
    for value in (place, raw.get("description"), raw.get("bodyPreview")):
        found = MEETING_LINK.search(value[:20000]) if isinstance(value, str) else None
        if found and plain_link(found.group(0)):
            return found.group(0)
    return None

def bounded_read(stream):
    data = stream.read(MAX_BODY + 1)
    if len(data) > MAX_BODY:
        raise ValueError("calendar response exceeded 1 MiB")
    return data

def http_json(url, body=None):
    if not TOKEN:
        raise ValueError("CALENDAR_TOKEN is not configured")
    if not TOKEN.isascii() or any(ord(c) < 33 or ord(c) == 127 for c in TOKEN):
        raise ValueError("CALENDAR_TOKEN contains invalid characters")
    headers = {"Accept": "application/json", "Authorization": "Bearer " + TOKEN}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
    request = urllib.request.Request(url, data=data, headers=headers)
    try:
        with OPENER.open(request, timeout=15) as response:
            if response.status not in (200, 201):
                raise ValueError(f"calendar service answered HTTP {response.status}")
            return json.loads(bounded_read(response).decode("utf-8"))
    except urllib.error.HTTPError as exc:
        raise Refused(exc.code) from None
    except urllib.error.URLError as exc:
        raise ValueError("calendar service could not be reached") from exc

def rfc3339(seconds):
    return dt.datetime.fromtimestamp(seconds, dt.timezone.utc).isoformat().replace("+00:00", "Z")

def page_of(data, key, more, whole):
    """The events of an answer; `whole` refuses an answer that says there are more."""
    if not isinstance(data, dict) or not isinstance(data.get(key, []), list):
        raise ValueError("calendar service answered something else than events")
    if whole and data.get(more):
        raise ValueError(f"the window holds more than {MAX_EVENTS} events: ask about fewer days")
    return data.get(key, [])

def google_events(calendar_id, time_min, time_max, limit, whole=False):
    quoted = urllib.parse.quote(calendar_id, safe="")
    query = urllib.parse.urlencode({
        "singleEvents": "true", "orderBy": "startTime", "timeMin": rfc3339(time_min),
        "timeMax": rfc3339(time_max), "maxResults": str(limit),
    })
    data = http_json(f"https://www.googleapis.com/calendar/v3/calendars/{quoted}/events?{query}")
    return page_of(data, "items", "nextPageToken", whole)

def microsoft_events(calendar_id, time_min, time_max, limit, whole=False):
    if calendar_id in ("", "primary"):
        base = "https://graph.microsoft.com/v1.0/me/calendarView"
    else:
        base = "https://graph.microsoft.com/v1.0/me/calendars/" + urllib.parse.quote(calendar_id, safe="") + "/calendarView"
    query = urllib.parse.urlencode({
        "startDateTime": rfc3339(time_min), "endDateTime": rfc3339(time_max),
        "$top": str(limit), "$orderby": "start/dateTime",
    })
    data = http_json(base + "?" + query)
    return page_of(data, "value", "@odata.nextLink", whole)

def validate_mode(raw=None):
    mode = MODE if raw is None else raw
    if mode not in ("", "freebusy"):
        raise ValueError("CALENDAR_MODE must be empty or 'freebusy'")
    return mode

def parse_max_age(raw):
    if raw == "":
        return None
    if not isinstance(raw, str) or not re.fullmatch(r"[0-9]+", raw):
        raise ValueError("CALENDAR_MAX_AGE_SECONDS must be 1\u201386400")
    value = int(raw)
    if not 1 <= value <= 86400:
        raise ValueError("CALENDAR_MAX_AGE_SECONDS must be 1\u201386400")
    return value

def fixture_events(window=None):
    if not FIXTURE:
        raise ValueError("CALENDAR_FIXTURE is not configured")
    if os.path.islink(FIXTURE):
        raise ValueError("CALENDAR_FIXTURE must not be a link")
    max_age = parse_max_age(MAX_AGE_SECONDS)
    with open(FIXTURE, "rb") as stream:
        data = bounded_read(stream)
    value = json.loads(data.decode("utf-8"))
    if window is not None and isinstance(value, dict) and value.get("provider") == "agenda-freebusy":
        # The absence of a busy block only means free inside this projection.
        calendar_id, start, end = window
        if value.get("calendar_id") != calendar_id:
            raise ValueError("calendar is outside the Free/Busy projection")
        if not unix_arg(value, "from_unix") <= start < end <= unix_arg(value, "to_unix"):
            raise ValueError("requested time including buffer is outside the Free/Busy projection")
        events = value.get("events")
        if not isinstance(events, list) or any(not isinstance(e, dict) or e.get("calendar_id") != calendar_id for e in events):
            raise ValueError("inconsistent Free/Busy projection")
    if max_age is not None:
        if not isinstance(value, dict) or not isinstance(value.get("events"), list):
            raise ValueError("the fixture is a JSON object with an events array and generated_at_unix")
        generated = value.get("generated_at_unix")
        if isinstance(generated, bool) or not isinstance(generated, int):
            raise ValueError("calendar fixture is stale or future-dated")
        now = int(dt.datetime.now(dt.timezone.utc).timestamp())
        if generated > now or now - generated > max_age:
            raise ValueError("calendar fixture is stale or future-dated")
        return value["events"]
    if isinstance(value, dict) and isinstance(value.get("events"), list):
        return value["events"]
    if isinstance(value, list):
        return value
    raise ValueError("the fixture is a JSON object with an events array")

def raw_events(calendar_id, time_min, time_max, limit, whole=False):
    if TRANSPORT == "fixture":
        return fixture_events((calendar_id, time_min, time_max) if whole else None)
    if TRANSPORT == "google":
        return google_events(calendar_id, time_min, time_max, limit, whole)
    if TRANSPORT == "microsoft":
        return microsoft_events(calendar_id, time_min, time_max, limit, whole)
    raise ValueError("CALENDAR_TRANSPORT must be fixture, google or microsoft")

def list_events(args):
    if not isinstance(args, dict):
        raise ValueError("arguments must be an object")
    now = int(dt.datetime.now(dt.timezone.utc).timestamp())
    time_min = unix_arg(args, "time_min", now - 24 * 3600)
    time_max = unix_arg(args, "time_max", now + 14 * 24 * 3600)
    limit = args.get("limit", 25)
    if isinstance(limit, bool) or not isinstance(limit, int) or not 1 <= limit <= MAX_EVENTS:
        raise ValueError(f"limit must be 1–{MAX_EVENTS}")
    if time_max <= time_min:
        raise ValueError("time_max must be after time_min")
    calendar_id = clean_text(args.get("calendar_id", "primary"), "calendar_id", 300, True)
    raw = raw_events(calendar_id, time_min, time_max, limit)
    events = []
    for item in raw:
        event = normalize_event(item, calendar_id)
        if event["calendar_id"] == calendar_id and event["end_unix"] > time_min and event["start_unix"] < time_max:
            events.append(event)
        if len(events) >= limit:
            break
    events.sort(key=lambda e: (e["start_unix"], e["id"]))
    return {
        "schema": SCHEMA,
        "provider": TRANSPORT,
        "generated_at_unix": now,
        "events": events,
    }

def get_event(args):
    if not isinstance(args, dict):
        raise ValueError("arguments must be an object")
    event_id = clean_text(args.get("event_id"), "event_id", 300, True)
    calendar_id = clean_text(args.get("calendar_id", "primary"), "calendar_id", 300, True)
    if TRANSPORT == "fixture":
        matches = [normalize_event(item, calendar_id) for item in fixture_events() if isinstance(item, dict) and item.get("id") == event_id]
        matches = [event for event in matches if event["calendar_id"] == calendar_id]
    elif TRANSPORT == "google":
        url = "https://www.googleapis.com/calendar/v3/calendars/{}/events/{}".format(
            urllib.parse.quote(calendar_id, safe=""), urllib.parse.quote(event_id, safe=""))
        matches = [normalize_event(http_json(url), calendar_id)]
    elif TRANSPORT == "microsoft":
        if calendar_id in ("", "primary"):
            url = "https://graph.microsoft.com/v1.0/me/events/" + urllib.parse.quote(event_id, safe="")
        else:
            url = "https://graph.microsoft.com/v1.0/me/calendars/{}/events/{}".format(
                urllib.parse.quote(calendar_id, safe=""), urllib.parse.quote(event_id, safe=""))
        matches = [normalize_event(http_json(url), calendar_id)]
    else:
        raise ValueError("CALENDAR_TRANSPORT must be fixture, google or microsoft")
    if not matches:
        raise ValueError("event not found")
    return {"schema": SCHEMA, "provider": TRANSPORT, "generated_at_unix": int(dt.datetime.now(dt.timezone.utc).timestamp()), "events": matches[:1]}

def zone_arg(args):
    name = clean_text(args.get("time_zone"), "time_zone", 64, True)
    try:
        return ZoneInfo(name)
    except Exception:
        raise ValueError(f"time_zone {name!r} is not known here (e.g. Asia/Tokyo; on Windows, pip install tzdata)") from None

def is_free(raw):
    """An event that takes no time: cancelled, declined, or marked as free. A tentative one takes it."""
    if raw.get("status") == "cancelled" or raw.get("isCancelled") is True or raw.get("transparency") == "transparent" or raw.get("showAs") == "free":
        return True
    response = raw.get("responseStatus")
    if isinstance(response, dict) and response.get("response") == "declined":
        return True
    attendees = raw.get("attendees")
    return isinstance(attendees, list) and any(isinstance(a, dict) and a.get("self") is True and a.get("responseStatus") == "declined" for a in attendees)

def busy_times(calendar_id, time_min, time_max, zone):
    """What is taken in the window, merged. An all-day event takes the days of `zone`."""
    raw = raw_events(calendar_id, time_min, time_max, MAX_EVENTS, True)
    spans = []
    for item in raw:
        event = normalize_event(item, calendar_id)
        if event["calendar_id"] != calendar_id or is_free(item):
            continue
        start, end = event["start_unix"], event["end_unix"]
        dates = [item[k].get("date") if isinstance(item.get(k), dict) else None for k in ("start", "end")]
        if item.get("isAllDay") is True:
            dates = [item[k].get("dateTime", "")[:10] if isinstance(item.get(k), dict) else None for k in ("start", "end")]
        if all(isinstance(d, str) and d for d in dates):
            start, end = (int(dt.datetime.combine(dt.date.fromisoformat(d), dt.time(), zone).timestamp()) for d in dates)
        if end > time_min and start < time_max:
            spans.append((start, end))
    out = []
    for start, end in sorted(spans):
        if out and start <= out[-1][1]:
            out[-1] = (out[-1][0], max(out[-1][1], end))
        else:
            out.append((start, end))
    return out

def small_int(args, name, default, low, high):
    value = args.get(name, default)
    if isinstance(value, bool) or not isinstance(value, int) or not low <= value <= high:
        raise ValueError(f"{name} must be {low}\u2013{high}")
    return value

def find_free(args):
    """Free times to offer: on the days asked for, in the working hours of `time_zone`."""
    if not isinstance(args, dict):
        raise ValueError("arguments must be an object")
    calendar_id = clean_text(args.get("calendar_id", "primary"), "calendar_id", 300, True)
    time_min, time_max, zone = unix_arg(args, "time_min"), unix_arg(args, "time_max"), zone_arg(args)
    if not time_min < time_max <= time_min + 62 * 86400:
        raise ValueError("time_max must be after time_min, by at most 62 days")
    length = small_int(args, "minutes", 60, 5, 720) * 60
    gap = small_int(args, "buffer_minutes", 15, 0, 240) * 60
    first, last = small_int(args, "from_hour", 10, 0, 23), small_int(args, "to_hour", 18, 1, 24)
    limit, per_day = small_int(args, "limit", 5, 1, 50), small_int(args, "per_day", 1, 1, 10)
    if last <= first:
        raise ValueError("to_hour must be after from_hour")
    skip = args.get("skip_dates", [])
    if not isinstance(skip, list) or len(skip) > 100 or any(not isinstance(d, str) or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", d) for d in skip):
        raise ValueError("skip_dates is a list of at most 100 dates, YYYY-MM-DD")
    weekends = args.get("weekends", False)
    if not isinstance(weekends, bool):
        raise ValueError("weekends must be true or false")
    busy = busy_times(calendar_id, max(time_min - gap, 0), time_max + gap, zone)
    slots, date = [], dt.datetime.fromtimestamp(time_min, zone).date()
    while len(slots) < limit:
        opens = dt.datetime.combine(date, dt.time(first), zone)
        if opens.timestamp() >= time_max:
            break
        closes = min(int(opens.timestamp()) + (last - first) * 3600, time_max)
        at, found = max(int(opens.timestamp()), time_min), 0
        at += -at % 1800  # on the hour or the half
        if (weekends or date.weekday() < 5) and date.isoformat() not in skip:
            while at + length <= closes and found < per_day and len(slots) < limit:
                taken = next((e for s, e in busy if s < at + length + gap and e > at - gap), None)
                if taken is None:
                    slots.append({"start_unix": at, "end_unix": at + length, "start": dt.datetime.fromtimestamp(at, zone).isoformat(), "end": dt.datetime.fromtimestamp(at + length, zone).isoformat()})
                    found, at = found + 1, at + length + gap
                else:
                    at = taken + gap
                at += -at % 1800
        date += dt.timedelta(days=1)
    return {"schema": "cpt.calendar-free/1", "provider": TRANSPORT, "generated_at_unix": int(dt.datetime.now(dt.timezone.utc).timestamp()),
            "calendar_id": calendar_id, "time_zone": zone.key, "slots": slots}

def create_event(args):
    """One event in the person's own calendar. The same request twice makes one event."""
    if WRITE != "create":
        raise ValueError("this calendar is read only (the operator sets CALENDAR_WRITE=create to allow it)")
    if not isinstance(args, dict):
        raise ValueError("arguments must be an object")
    unknown = sorted(set(args) - {"calendar_id", "title", "start_unix", "end_unix", "time_zone", "online", "description"})
    if unknown:
        raise ValueError(f"unknown argument {unknown[0]!r} (nobody is invited by this tool)")
    calendar_id = clean_text(args.get("calendar_id", "primary"), "calendar_id", 300, True)
    title, zone = clean_text(args.get("title"), "title", 200, True), zone_arg(args)
    start, end = unix_arg(args, "start_unix"), unix_arg(args, "end_unix")
    if not start < end <= start + 86400:
        raise ValueError("end_unix must be after start_unix, by at most a day")
    online = args.get("online", False)
    if not isinstance(online, bool):
        raise ValueError("online must be true or false")
    words = clean_text(args.get("description", " ") or " ", "description", 1000).strip()
    # The id is made of the request, so a retry after a lost answer finds the event it made.
    key = hashlib.sha256(json.dumps([calendar_id, title, start, end, online, words], ensure_ascii=False).encode()).hexdigest()[:40]
    made = existing(calendar_id, key, start, end)
    if made is None:
        if any(s < end and e > start for s, e in busy_times(calendar_id, start, end, zone)):
            raise ValueError("that time is taken in this calendar: nothing was made")
        made = insert(calendar_id, key, title, start, end, zone, online, words)
    return {"schema": SCHEMA, "provider": TRANSPORT, "generated_at_unix": int(dt.datetime.now(dt.timezone.utc).timestamp()), "events": [normalize_event(made, calendar_id)]}

def calendar_url(calendar_id):
    quoted = urllib.parse.quote(calendar_id, safe="")
    if TRANSPORT == "google":
        return f"https://www.googleapis.com/calendar/v3/calendars/{quoted}/events"
    return "https://graph.microsoft.com/v1.0/me/" + ("events" if calendar_id == "primary" else f"calendars/{quoted}/events")

def existing(calendar_id, key, start, end):
    if TRANSPORT == "fixture":
        return next((e for e in fixture_events() if isinstance(e, dict) and e.get("id") == key), None)
    if TRANSPORT == "google":
        try:
            found = http_json(calendar_url(calendar_id) + "/" + key)
        except Refused as exc:
            if exc.code == 404:
                return None
            raise
        if found.get("status") == "cancelled":
            raise ValueError("this event was made before and then deleted: change its title to make it again")
        return found
    if TRANSPORT == "microsoft":
        return next((e for e in microsoft_events(calendar_id, start, end, MAX_EVENTS, True) if isinstance(e, dict) and e.get("transactionId") == key), None)
    raise ValueError("CALENDAR_TRANSPORT must be fixture, google or microsoft")

def insert(calendar_id, key, title, start, end, zone, online, words):
    if TRANSPORT == "fixture":
        event = {"id": key, "calendar_id": calendar_id, "title": title, "start_unix": start, "end_unix": end, "confirmed": True}
        if online:
            event["join_url"] = f"https://meet.google.com/{key[:10]}"
        write_fixture(fixture_events() + [event])
        return event
    if TRANSPORT == "google":
        body = {"id": key, "summary": title, "description": words, "start": {"dateTime": rfc3339(start), "timeZone": zone.key}, "end": {"dateTime": rfc3339(end), "timeZone": zone.key}}
        if online:
            body["conferenceData"] = {"createRequest": {"requestId": key, "conferenceSolutionKey": {"type": "hangoutsMeet"}}}
        return http_json(calendar_url(calendar_id) + "?conferenceDataVersion=1&sendUpdates=none", body)
    body = {"subject": title, "body": {"contentType": "text", "content": words}, "transactionId": key,
            "start": {"dateTime": rfc3339(start)[:-1], "timeZone": "UTC"}, "end": {"dateTime": rfc3339(end)[:-1], "timeZone": "UTC"}}
    if online:
        body["isOnlineMeeting"] = True
    return http_json(calendar_url(calendar_id), body)

def write_fixture(events):
    fd, temp = tempfile.mkstemp(prefix=".calendar-", dir=os.path.dirname(os.path.abspath(FIXTURE)))
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as stream:
            json.dump({"events": events}, stream, ensure_ascii=False)
        os.replace(temp, FIXTURE)
    except BaseException:
        os.unlink(temp)
        raise

LIST_EVENTS_TOOL = {
    "name": "list_events",
    "description": "List calendar events overlapping a Unix-time window. Read-only; returns cpt.calendar-events/1 structured content.",
    "inputSchema": {"type": "object", "properties": {
        "calendar_id": {"type": "string"}, "time_min": {"type": "integer"},
        "time_max": {"type": "integer"}, "limit": {"type": "integer"}},
    },
}
GET_EVENT_TOOL = {
    "name": "get_event",
    "description": "Fetch one calendar event by id. Read-only; returns cpt.calendar-events/1 structured content.",
    "inputSchema": {"type": "object", "properties": {"calendar_id": {"type": "string"}, "event_id": {"type": "string"}}, "required": ["event_id"]},
}
FIND_FREE_TOOL = {
    "name": "find_free",
    "description": "Find free times to offer for a meeting, in the working hours of a time zone. Read-only; returns cpt.calendar-free/1 structured content.",
    "inputSchema": {"type": "object", "properties": {
        "calendar_id": {"type": "string"}, "time_min": {"type": "integer"}, "time_max": {"type": "integer"}, "time_zone": {"type": "string"},
        "minutes": {"type": "integer"}, "buffer_minutes": {"type": "integer"}, "from_hour": {"type": "integer"}, "to_hour": {"type": "integer"},
        "per_day": {"type": "integer"}, "limit": {"type": "integer"}, "weekends": {"type": "boolean"}, "skip_dates": {"type": "array", "items": {"type": "string"}}},
        "required": ["time_min", "time_max", "time_zone"]},
}
CREATE_EVENT_TOOL = {
    "name": "create_event",
    "description": "Put one event in the person's own calendar, with an online meeting link if online is true. Invites nobody; refuses a time that is taken.",
    "inputSchema": {"type": "object", "properties": {
        "calendar_id": {"type": "string"}, "title": {"type": "string"}, "start_unix": {"type": "integer"}, "end_unix": {"type": "integer"},
        "time_zone": {"type": "string"}, "online": {"type": "boolean"}, "description": {"type": "string"}},
        "required": ["title", "start_unix", "end_unix", "time_zone"]},
}
TOOL_HANDLERS = {
    "list_events": list_events,
    "get_event": get_event,
    "find_free": find_free,
    "create_event": create_event,
}

def advertised_tools():
    if validate_mode() == "freebusy":
        return [FIND_FREE_TOOL]
    tools = [LIST_EVENTS_TOOL, GET_EVENT_TOOL, FIND_FREE_TOOL]
    if WRITE == "create":
        tools.append(CREATE_EVENT_TOOL)
    return tools

TOOLS = advertised_tools()

def call(rid, params):
    name = params.get("name") if isinstance(params, dict) else None
    enabled = {tool["name"] for tool in advertised_tools()}
    tool = TOOL_HANDLERS.get(name) if isinstance(name, str) and name in enabled else None
    if tool is None:
        error(rid, -32602, "unknown tool")
        return
    try:
        value = tool(params.get("arguments") or {})
        text = f"{len(value['slots'])} free time(s)" if "slots" in value else f"{len(value['events'])} event(s)"
        result(rid, {"content": [{"type": "text", "text": text}], "structuredContent": value, "isError": False})
    except Exception as exc:
        message = " ".join(str(exc).split())[:500]
        result(rid, {"content": [{"type": "text", "text": message}], "structuredContent": {"status": "error", "error": message}, "isError": True})

def handle(msg):
    rid = msg.get("id")
    if rid is None:
        return
    method = msg.get("method")
    if method == "initialize":
        params = msg.get("params") if isinstance(msg.get("params"), dict) else {}
        version = params.get("protocolVersion") if isinstance(params.get("protocolVersion"), str) and len(params.get("protocolVersion")) < 100 else "2024-11-05"
        result(rid, {"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "cpt-calendar", "version": "1"}})
    elif method == "ping":
        result(rid, {})
    elif method == "tools/list":
        result(rid, {"tools": advertised_tools()})
    elif method == "tools/call":
        call(rid, msg.get("params") if isinstance(msg.get("params"), dict) else {})
    elif rid is not None:
        error(rid, -32601, "method not found")

def messages():
    """Bounded newline JSON messages; an overlong line is skipped, not held in memory."""
    while True:
        line = sys.stdin.buffer.readline(MAX_MESSAGE + 1)
        if not line:
            return
        if len(line) > MAX_MESSAGE:
            while line and not line.endswith(b"\n"):
                line = sys.stdin.buffer.readline(MAX_MESSAGE + 1)
                if len(line) > MAX_MESSAGE:
                    continue
            continue
        try:
            yield json.loads(line.decode("utf-8"))
        except (UnicodeDecodeError, ValueError, RecursionError):
            continue


def main():
    for msg in messages():
        if isinstance(msg, dict):
            try:
                handle(msg)
            except BrokenPipeError:
                return
            except Exception as exc:
                if msg.get("id") is not None:
                    error(msg.get("id"), -32603, " ".join(str(exc).split())[:500])

if __name__ == "__main__":
    main()
