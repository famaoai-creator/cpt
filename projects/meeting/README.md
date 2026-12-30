# cpt-meeting — production meeting orchestration

`projects/meeting` turns a fresh calendar snapshot into the CPT meeting chain:

1. ask cpt to record a due meeting (`cpt capture-audio capture`);
2. after recording, have what closed since the last tick transcribed (by Voice, or whoever provides `cpt.meeting-transcribe/1`), in the recording folder named by cpt's own capture evidence;
3. when transcription is complete, publish the clean transcript through `cpt intake put` into the compartment's `transcripts` drop source;
4. let ordinary CPT intake/recipes (for example `kits/meeting-minutes`) open the minutes Work.

The orchestrator runs outside sessions, uses `cpt_client` for every cpt call, and never writes a compartment inbox directly. Transcript publication is idempotent: the file name is `<event>-<start>.md`; if cpt says it is already there, the tick reports `already-present` instead of replacing it.

The snapshot is only the orchestrator's schedule view; it is **not** a recording authorization. For calendar-rule recording, the same events must already come through the compartment's configured calendar intake source and be accepted onto its agenda (by a person or an explicit `agenda` rule); cpt then applies the `record` rule. For exact-window events listed in `events = [...]`, media.toml must contain the matching grant. This separation is intentional: the orchestrator never widens permission.

## Settings

Write `<config>/ext/meeting.toml` and accept it with `cpt ext accept`:

```toml
cpt.scopes = ["company-a"]

folder = "/absolute/tree/company-a"
calendar_snapshot = "/absolute/operator/calendar.json"
max_snapshot_age_seconds = 300
source = "transcripts"
# Optional exact-window grants, as in the Playground's armed events:
events = ["manual-event-id"]

# Optional: transcribe with whoever provides it (Voice: projects/voice/README.md).
[cpt.uses.transcribe]
contract = "cpt.meeting-transcribe/1"
need = "optional"                       # "required": no tick at all without it

# Optional, with the above:
[transcript]
publish = true                          # the default
# prompt_file = "meeting-hint.txt"      # a .txt in the folder of the recordings
```

Which program transcribes, and with which model, is in the provider's own registration, not here. When it cannot be used, the meeting is still recorded and the item's `transcript` says why: `no-provider` when nobody provides it, `not-transcribed` with an `error` when someone does and something is wrong (not accepted, another build, two providers). `cpt ext resolve meeting transcribe --compartment <c>` answers the same without a tick. With `need = "required"` the tick stops before it records anything.

The older `[voice]` table (`command`, `provider`, `publish`, `prompt_file`) still works as before, unpinned. Having both it and `[cpt.uses.transcribe]` is an error.

`folder` is only where the orchestrator asks cpt which compartment it is serving; it must be inside the compartment. Voice files are read from the folder in cpt's capture evidence, so `media.toml` / `voice.toml` remain the authority for where recordings and transcripts live. The calendar snapshot must be fresh and either `cpt.meeting-calendar/1` (the existing Playground shape) or `cpt.calendar-events/1` (`projects/calendar`). Event ids that will be published must also be safe intake file names (`A–Z`, `a–z`, `0–9`, `.`, `_`, `-`); otherwise transcription still happens but publication reports why it did not.

## Joining

With `[join]`, a live tick opens the meeting's link for you from two minutes before the start until the end:

```toml
[join]
command = ["/usr/bin/open"]                # an absolute program; the link becomes its last argument
hosts = ["meet.google.com", "*.zoom.us"]   # links to anything else are refused
opened = "/absolute/operator/joined"       # an existing folder: one mark per meeting
```

It only opens the page: you join, as yourself. No bot enters the meeting, and nothing is recorded because of it. The link comes from the snapshot's `join_url`, so only from an event you accepted. Each meeting is opened once, also when two ticks run together (`docs/formal/projects/meeting_join_once.py`); if a tick dies in between, open the link from your calendar. The item's `join.status` is `due` (dry run), `opened`, `already-opened`, `no-link`, `refused` or `failed`.

## Run

```sh
cargo install --locked --path projects/meeting
cpt-meeting /absolute/bin/cpt tick          # dry report
cpt-meeting /absolute/bin/cpt tick --live   # record/transcribe/publish
```

Use an operator timer (cron, launchd, systemd timer) for the tick and regenerate the calendar snapshot first (normally with `projects/calendar/bin/cpt-calendar-snapshot.py`, which reaches the connector through `cpt act read`). `--live` is deliberately explicit: without it the tick only validates configuration and reports what the calendar contains. In a dry run, `capture-due` means the schedule window is open. CPT checks recording authorization at capture time.

The output is `cpt.meeting-orchestration-tick/1`. Per event it includes capture status, transcript progress, and intake publication. The transcription itself is resumable and keeps per-segment state; cpt decides whether recording is authorized. This project does not widen recording permission.

## Relationship to Playground

`projects/playground` remains the experimental harness. This project is the narrower production path: no ad hoc transcription expiry, screenshots, memos or agenda-source discovery yet. Those should be added as stable, tested features here rather than by depending on Playground internals.

The two share one rule, not each other: how far a recording may reach around its event, where an overrun stops, how old a schedule may be, and whether cpt's evidence is of the event are `cpt_client::recording`, over `cpt_core::recording`, which cpt itself decides with. What only a meeting has (its link, Voice, the transcript) stays in the projects.
