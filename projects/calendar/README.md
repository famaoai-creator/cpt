# cpt-calendar — read-only calendar connector

`projects/calendar` is a narrow MCP stdio connector for calendar reads. It normalizes events as `cpt.calendar-events/1` and has **no create, update, delete, RSVP or send tool**.

## Tools

- `list_events`: events overlapping a Unix-time window (`calendar_id`, `time_min`, `time_max`, `limit`)
- `get_event`: one event by id

Every response is JSON-RPC content plus `structuredContent`. Errors are MCP tool errors; authentication tokens are never printed.

## Transports

| `CALENDAR_TRANSPORT` | Use |
|---|---|
| `fixture` | Read a local JSON file (`CALENDAR_FIXTURE`). Useful for tests, EventKit exports and operator-controlled snapshots. |
| `google` | Google Calendar API v3 `events.list` / `events.get` on `www.googleapis.com` only. |
| `microsoft` | Microsoft Graph `calendarView` / event read on `graph.microsoft.com` only. |

Environment:

```text
CALENDAR_TRANSPORT=fixture|google|microsoft
CALENDAR_FIXTURE=/absolute/path/events.json       # fixture only
CALENDAR_TOKEN=<bearer token>                     # google/microsoft, normally injected from cpt secrets
```

The connector does not implement OAuth renewal and does not execute a token command. Put a short-lived token in the compartment secret and let cpt inject it as the connector environment. HTTP redirects are refused, responses are capped at 1 MiB, and each call reads at most 100 events.

## Fixture format

Either a bare array or an object with `events`. Events may already use the normalized fields:

```json
{
  "events": [
    {
      "id": "standup",
      "calendar_id": "primary",
      "start_unix": 1766000000,
      "end_unix": 1766003600,
      "confirmed": true,
      "title": "Standup"
    }
  ]
}
```

Google-shaped `start.dateTime` / `end.dateTime`, Microsoft-shaped `start.dateTime`, and all-day `date` values are normalized. An EventKit exporter can write this same JSON file and then be used through the fixture transport without giving the connector direct calendar access.

## cpt connection example

```toml
[calendar]
kind = "connector"
command = "python3"
args = ["/absolute/path/to/projects/calendar/bin/cpt-calendar-mcp.py"]
hosts = ["www.googleapis.com"]
reads = ["list_events", "get_event"]
env = { CALENDAR_TRANSPORT = "google", CALENDAR_TOKEN = "{secret:google-calendar}" }
```

Use one connection per compartment and token. For `CALENDAR_TRANSPORT=microsoft`, make the host list `["graph.microsoft.com"]` instead. For the fixture transport no network host is needed. Do not give a token that can write calendar data to this connector; defense in depth depends on the token also being read-only.

## Meeting pipeline

`projects/meeting` reads a fresh snapshot file (`cpt.meeting-calendar/1` or `cpt.calendar-events/1`). `bin/cpt-calendar-snapshot.py` writes that file atomically, but it does not start or directly call the connector: it reads `<config>/ext/calendar.toml`, calls the configured connector through `cpt act read ... --ext calendar`, and preserves the connector generation time. Future timestamps and data older than 300 seconds are rejected.

```toml
cpt.scopes = ["company-a"]

connection = "calendar"
calendar_id = "primary"
output = "/absolute/operator/calendar.json"
seconds_before = 3600
seconds_after = 1209600
limit = 100
```

Run it outside sessions, for example from cron/launchd/systemd before the meeting tick:

```sh
python3 projects/calendar/bin/cpt-calendar-snapshot.py /absolute/bin/cpt /absolute/tree/company-a
```

Its result is `cpt.calendar-snapshot/1`. A read filtered by cpt is reported as `status = "not-read"` and an existing snapshot is not replaced. A platform exporter such as EventKit can instead write the same snapshot file directly when the operator intentionally uses that local export path.
