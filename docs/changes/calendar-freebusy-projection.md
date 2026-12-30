# Cross-compartment Anonymized Free/Busy Projection (`projects/calendar`)

## Prior Behavior

- `projects/calendar/bin/cpt-calendar-mcp.py` always advertised `list_events` and `get_event` alongside `find_free` (and `create_event` when `CALENDAR_WRITE=create`).
- `CALENDAR_TRANSPORT=fixture` read local fixture JSON files without enforcing a maximum age on `generated_at_unix`.
- There was no built-in helper to project cross-compartment `cpt agenda` items (e.g., personal `self` plus multiple company compartments) into an anonymized `Busy`-only fixture for `find_free`.

## New Behavior (0 core changes)

- **`projects/calendar/bin/cpt-calendar-mcp.py`** gains two optional environment controls:
  - `CALENDAR_MODE=freebusy`: advertises and enables `find_free` only (`list_events`, `get_event`, and `create_event` are hidden and rejected with JSON-RPC `-32602`, even when `CALENDAR_WRITE=create`). Invalid values fail closed.
  - `CALENDAR_MAX_AGE_SECONDS=<1–86400>`: requires fixture JSON to be an object with an integer `generated_at_unix` that is not in the future and no older than the configured age.
- **`projects/calendar/bin/cpt-calendar-freebusy.py`** (operator-only, outside CPT sessions):
  - Reads `<config>/ext/calendar-freebusy.toml` via `cpt settings calendar-freebusy` and enforces `[cpt] scopes`.
  - Queries `cpt agenda` across all compartments (including `self`) or the configured subset.
  - Strips titles, compartment names, references, notes, and actors down to merged, optionally buffered/rounded `"Busy"` blocks (`cpt.calendar-events/1`), including only `kind == "event"` and `state == "open"` items (plus optional `add`/`change` event proposals and all-day events converted to exclusive end dates).
  - Writes the fixture atomically (refusing symlinks and payloads over 256 KiB) and outputs `cpt.calendar-freebusy/1` summary counts only.
- Adds schema [`projects/calendar/schemas/cpt.calendar-freebusy-1.schema.json`](../../projects/calendar/schemas/cpt.calendar-freebusy-1.schema.json) and formal model [`docs/formal/projects/calendar_freebusy.py`](../formal/projects/calendar_freebusy.py).

## Migration

Regenerate any preview `agenda-freebusy` fixtures with the updated projector. Earlier snapshots lacked the calendar ID and time range needed to distinguish free time from missing coverage. The connector now rejects availability requests outside that calendar or range, including meeting buffers. Other fixture providers keep their existing behavior.
