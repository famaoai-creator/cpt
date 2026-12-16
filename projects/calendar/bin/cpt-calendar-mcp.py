#!/usr/bin/env python3
"""Read-only calendar connector (MCP stdio): fixture, Google Calendar, Microsoft Graph.

The connector never creates, changes or deletes calendar events. Its only write operation
is none: tools return normalized events as cpt.calendar-events/1 structured content.

Configuration (usually through cpt connections.toml env):
  CALENDAR_TRANSPORT   fixture | google | microsoft
  CALENDAR_FIXTURE     JSON file for fixture, with an events array
  CALENDAR_TOKEN       bearer token for google/microsoft (never printed)
"""
import datetime as dt
import json
import os
import re
import sys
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

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

OPENER = urllib.request.build_opener(NoRedirect)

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

def bounded_read(stream):
    data = stream.read(MAX_BODY + 1)
    if len(data) > MAX_BODY:
        raise ValueError("calendar response exceeded 1 MiB")
    return data

def http_json(url):
    if not TOKEN:
        raise ValueError("CALENDAR_TOKEN is not configured")
    if not TOKEN.isascii() or any(ord(c) < 33 or ord(c) == 127 for c in TOKEN):
        raise ValueError("CALENDAR_TOKEN contains invalid characters")
    request = urllib.request.Request(url, headers={"Accept": "application/json", "Authorization": "Bearer " + TOKEN})
    try:
        with OPENER.open(request, timeout=15) as response:
            if response.status != 200:
                raise ValueError(f"calendar service answered HTTP {response.status}")
            return json.loads(bounded_read(response).decode("utf-8"))
    except urllib.error.HTTPError as exc:
        raise ValueError(f"calendar service answered HTTP {exc.code}") from None
    except urllib.error.URLError as exc:
        raise ValueError("calendar service could not be reached") from exc

def rfc3339(seconds):
    return dt.datetime.fromtimestamp(seconds, dt.timezone.utc).isoformat().replace("+00:00", "Z")

def google_events(calendar_id, time_min, time_max, limit):
    quoted = urllib.parse.quote(calendar_id, safe="")
    query = urllib.parse.urlencode({
        "singleEvents": "true", "orderBy": "startTime", "timeMin": rfc3339(time_min),
        "timeMax": rfc3339(time_max), "maxResults": str(limit),
    })
    data = http_json(f"https://www.googleapis.com/calendar/v3/calendars/{quoted}/events?{query}")
    return data.get("items", []) if isinstance(data, dict) else []

def microsoft_events(calendar_id, time_min, time_max, limit):
    if calendar_id in ("", "primary"):
        base = "https://graph.microsoft.com/v1.0/me/calendarView"
    else:
        base = "https://graph.microsoft.com/v1.0/me/calendars/" + urllib.parse.quote(calendar_id, safe="") + "/calendarView"
    query = urllib.parse.urlencode({
        "startDateTime": rfc3339(time_min), "endDateTime": rfc3339(time_max),
        "$top": str(limit), "$orderby": "start/dateTime",
    })
    data = http_json(base + "?" + query)
    return data.get("value", []) if isinstance(data, dict) else []

def fixture_events():
    if not FIXTURE:
        raise ValueError("CALENDAR_FIXTURE is not configured")
    if os.path.islink(FIXTURE):
        raise ValueError("CALENDAR_FIXTURE must not be a link")
    with open(FIXTURE, "rb") as stream:
        data = bounded_read(stream)
    value = json.loads(data.decode("utf-8"))
    if isinstance(value, dict) and isinstance(value.get("events"), list):
        return value["events"]
    if isinstance(value, list):
        return value
    raise ValueError("the fixture is a JSON object with an events array")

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
    if TRANSPORT == "fixture":
        raw = fixture_events()
    elif TRANSPORT == "google":
        raw = google_events(calendar_id, time_min, time_max, limit)
    elif TRANSPORT == "microsoft":
        raw = microsoft_events(calendar_id, time_min, time_max, limit)
    else:
        raise ValueError("CALENDAR_TRANSPORT must be fixture, google or microsoft")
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

TOOLS = [
    {
        "name": "list_events",
        "description": "List calendar events overlapping a Unix-time window. Read-only; returns cpt.calendar-events/1 structured content.",
        "inputSchema": {"type": "object", "properties": {
            "calendar_id": {"type": "string"}, "time_min": {"type": "integer"},
            "time_max": {"type": "integer"}, "limit": {"type": "integer"}},
        },
    },
    {
        "name": "get_event",
        "description": "Fetch one calendar event by id. Read-only; returns cpt.calendar-events/1 structured content.",
        "inputSchema": {"type": "object", "properties": {"calendar_id": {"type": "string"}, "event_id": {"type": "string"}}, "required": ["event_id"]},
    },
]

def call(rid, params):
    name = params.get("name") if isinstance(params, dict) else None
    tool = {"list_events": list_events, "get_event": get_event}.get(name if isinstance(name, str) else "")
    if tool is None:
        error(rid, -32602, "unknown tool")
        return
    try:
        value = tool(params.get("arguments") or {})
        text = "{} event(s)".format(len(value.get("events", [])))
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
        result(rid, {"tools": TOOLS})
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
