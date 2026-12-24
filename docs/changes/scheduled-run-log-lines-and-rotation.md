# Scheduled runs write one JSON line each, with an id, and their logs no longer grow for good

Applies to what the OS scheduler runs: `cpt loop run <name>`, `cpt loop watch`, `cpt intake poll`.

## Before

Each run appended its pretty-printed JSON (many lines) to the job's log, which grew without limit. A run could not be matched with its line in the audit log.

## Now

- **When stdout is not a terminal, the answer is one line of JSON** (with `schema`), so the log has one line a run. At a terminal the output is as before. The fields are the same; `cpt intake poll` gains `at`.
- **`cpt loop run` has a run id**: `run.id` in [`cpt.loop-run/1`](../../schemas/cpt.loop-run-1.schema.json), and `loop_run` in the audit log's `cpt loop` / `run` line.
- **Logs rotate by size**: at the start of a run, a log over 8 MiB is moved to `<log>.1` (`.1` to `.2`, `.2` to `.3`; three old files are kept). The file is moved, never cut.
- **`cpt intake poll` and `cpt intake watch` stop what they started when told to end** (SIGINT, SIGTERM, SIGHUP) and exit `130`, like `cpt loop run`. Before, the signal ended cpt at once and the programs of the round (which run in their own process groups) could be left behind. A second signal ends cpt at once.

## What to change

A program that reads these logs by counting pretty-printed lines must read one JSON value per line instead. Programs that call the commands through `cpt_client` parse the answer as JSON and need no change.

See [reference/work.md](../reference/work.md).
