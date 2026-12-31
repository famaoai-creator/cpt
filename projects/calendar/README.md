# cpt-calendar — calendar connector

`projects/calendar` is a narrow MCP stdio connector: it reads events (`cpt.calendar-events/1`), finds free times (`cpt.calendar-free/1`) and, only when the operator turns it on, puts an event in your own calendar. It has **no update, delete, RSVP or send tool and never invites anyone**.

## Tools

- `list_events`: events overlapping a Unix-time window (`calendar_id`, `time_min`, `time_max`, `limit`)
- `get_event`: one event by id
- `find_free`: free times to offer (`time_min`, `time_max`, `time_zone`; optional `minutes` 60, `buffer_minutes` 15, `from_hour` 10, `to_hour` 18, `per_day` 1, `limit` 5, `weekends`, `skip_dates`). Tentative events count as taken; cancelled, declined and "free" ones do not. A window with more events than one answer holds is refused rather than half read.
- `create_event`: only with `CALENDAR_WRITE=create`. One event (`title`, `start_unix`, `end_unix`, `time_zone`; `online = true` asks Google Meet or Teams for a link). It refuses a time that is taken, and the same request twice makes one event. Between that look and the write another program may still take the time.

An event's online meeting is given as `join_url`: what the provider names, or a Meet, Teams, Zoom or Webex link in its location or description.

Every response is JSON-RPC content plus `structuredContent`. Errors are MCP tool errors; authentication tokens are never printed.

## Transports

| `CALENDAR_TRANSPORT` | Use |
|---|---|
| `fixture` | Read a local JSON file (`CALENDAR_FIXTURE`). Useful for tests, EventKit exports and operator-controlled snapshots. |
| `google` | Google Calendar API v3 `events.list` / `events.get` on `www.googleapis.com` only. |
| `microsoft` | Microsoft Graph `calendarView` / event read on `graph.microsoft.com` only. |

To add a provider, write one class in `bin/cpt-calendar-mcp.py` with `events`, `event`, `made` and `insert`, and name it in `PROVIDERS`. Its events use the fields of the fixture format below. The checks of what a tool is given, the free times, the refusal of a taken time and the normalized answer are shared. It asks its service with `ask(host, path, body)` (`cpt_https.py`), which sends the token to that host only.

Environment:

```text
CALENDAR_TRANSPORT=fixture|google|microsoft
CALENDAR_FIXTURE=/absolute/path/events.json       # fixture only
CALENDAR_TOKEN=<bearer token>                     # google/microsoft, normally injected from cpt secrets
CALENDAR_WRITE=create                             # optional: offer create_event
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

The connector loads `cpt_connector.py` and `cpt_https.py` from its own folder. If you run a copy of `cpt-calendar-mcp.py` elsewhere, copy all three files.

```toml
[calendar]
kind = "connector"
command = "python3"
args = ["/absolute/path/to/projects/calendar/bin/cpt-calendar-mcp.py"]
hosts = ["www.googleapis.com"]
reads = ["list_events", "get_event", "find_free"]
env = { CALENDAR_TRANSPORT = "google", CALENDAR_TOKEN = "{secret:google-calendar}" }
```

Use one connection per compartment and token. For `CALENDAR_TRANSPORT=microsoft`, make the host list `["graph.microsoft.com"]` instead. For the fixture transport no network host is needed. While `CALENDAR_WRITE` is not set, give it a read-only token: defense in depth depends on it.

To let it make events, set `CALENDAR_WRITE = "create"` in `env`, give a token that may write events, and add `effects = { "create_event" = "reversible" }`. cpt then asks you for each event (`cpt act deliver`) unless a rule of yours allows it.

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

## Cross-compartment Free/Busy (`self` + companies)

`bin/cpt-calendar-freebusy.py` aggregates open `event` entries from `cpt agenda` across `self` and company compartments (plus optional unaccepted `add`/`change` event proposals), strips all titles, compartments, notes, and references, merges overlapping spans (with optional buffer and rounding), and writes an anonymized `cpt.calendar-events/1` fixture containing only `"Busy"` blocks. It runs only as an operator outside CPT sessions and prints counts (`cpt.calendar-freebusy/1`).

Operator settings in `<config>/ext/calendar-freebusy.toml` (accepted via `cpt ext accept`):

```toml
cpt.scopes = ["*"] # or e.g. ["self", "company-a", "company-b"]

output = "/absolute/operator/freebusy.json"
calendar_id = "primary"
seconds_before = 3600
seconds_after = 2592000
# compartments = ["self", "company-a", "company-b"]
include_proposals = true
include_all_day = true
default_duration_minutes = 60
extra_busy_buffer_minutes = 0
round_minutes = 0 # 0 | 5 | 15 | 30 | 60
```

Run manually or periodically from `<config>/loops.toml`:

```sh
python3 projects/calendar/bin/cpt-calendar-freebusy.py /absolute/bin/cpt /absolute/tree
```

The projection records the calendar ID and time range even when no events are busy. `find_free` rejects other calendars and requests that extend beyond that range, including the requested buffer. Regenerate older Free/Busy projections before using them.

Expose the generated fixture through `connections.toml` using `CALENDAR_MODE = "freebusy"` (exposes `find_free` only; blocks `list_events`, `get_event`, and `create_event` even if `CALENDAR_WRITE = "create"`) and `CALENDAR_MAX_AGE_SECONDS = "900"` (fails closed if the snapshot is stale or future-dated):

```toml
[freebusy]
kind = "connector"
command = "python3"
args = ["/absolute/path/to/projects/calendar/bin/cpt-calendar-mcp.py"]
reads = ["find_free"]
env = { CALENDAR_TRANSPORT = "fixture", CALENDAR_FIXTURE = "/absolute/operator/freebusy.json", CALENDAR_MODE = "freebusy", CALENDAR_MAX_AGE_SECONDS = "900" }
```

- **Strict mode**: allow `freebusy` only in `self` (personal compartment). Company sessions never see cross-company busy times.
- **Delegated mode**: allow `freebusy` in company roles that propose meeting dates so each company can offer slots that avoid `self` and other companies' schedules without seeing any titles or compartment names.

Its result is `cpt.calendar-snapshot/1`. A read filtered by cpt is reported as `status = "not-read"` and an existing snapshot is not replaced. A platform exporter such as EventKit can instead write the same snapshot file directly when the operator intentionally uses that local export path.
