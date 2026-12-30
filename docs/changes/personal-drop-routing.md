# Single-window Routing on Personal `drop` Sources

## Prior Behavior

- `src/intake.rs` rejected `route` on all `kind = "drop"` sources and restricted `classify` to `kind = "pull"` sources (which only support hosted `codex:*` / `claude:*` sign-ins).
- Consequently, external entry points placing items via `cpt intake put` (e.g., CLI, chat, memo bridges) into the personal compartment (`personal = true`, conventionally `self`) could not reuse CPT's existing `route`, `classify`, `triage`, receiver filter, `dispatch` rule, or `cpt queue` pipeline.

## New Behavior

- A `kind = "drop"` source in the **personal compartment (`personal = true`)** with `handover = false` (default) may now define `[[intake.<name>.route]]` and/or `classify = "<read-only role>"`.
  - Non-personal `drop` sources and `handover = true` `drop` sources continue to reject `route` and `classify`.
  - Uniqueness of `personal = true` is enforced when routing/classifying a `drop` source (matching `device_poll`).
- **Route matching** on dropped files:
  - JSON objects match their fields directly (e.g., `field = "/from"` with `domains`).
  - Valid UTF-8 non-JSON files (`.md`, `.txt`, `.ics`, etc.) are exposed as `{ "name": "<rel>", "text": "<content>" }`.
  - Non-UTF-8 binary files are exposed as `{ "name": "<rel>" }`.
- **Delivery & safety invariants**:
  - Receiver filters (`intake` stage) run **before** landing in the receiver compartment (preserving C9). Held items remain in `self` with no work opened until `cpt filter pass` / `release_held` or `cpt intake dispatch --keep`.
  - Routed/dispatched files preserve safe ASCII extensions (e.g., `.md`, `.json`, `.ics`) via `intake::routed_rel` and are removed from `self` only after landing in the receiver.
  - `src/keep.rs` skips retention deletion for any drop file still pending in `classify` (`waiting`, `proposed`, or `held_for`).
  - Audit logs record `"event": "routed", "kind": "drop"`; `intake::pulled_as` continues to count only `kind == "pull"` sources.
  - `cpt intake status` checks that every route destination accepts from `<personal>/<source>`.
- Adds formal model [`docs/formal/boundaries/personal_drop_route.py`](../formal/boundaries/personal_drop_route.py).

## Migration

None. Existing non-personal `drop` sources and `pull` / `device` / `routed` sources are unchanged.
