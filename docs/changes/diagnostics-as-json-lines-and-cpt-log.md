# Warnings and notices on stderr are JSON lines outside a terminal, and `CPT_LOG=debug` adds detail

## Before

cpt wrote its warnings and notices (`cpt: the audit log's segment ... was sealed`, `cpt: mcp: a refusal is not in the audit log: ...`) as bare sentences wherever stderr went. In a log file they had no time and no run, and when several connectors of one agent shared a stderr nobody could tell which process a line came from. Nothing switched how much was said.

## Now

- **At a terminal nothing changes**: `cpt: <message>`. Control characters in a message are shown as escapes (`\u{1b}`), not obeyed.
- **When stderr is not a terminal (or `CPT_OUTPUT=json`)** each warning or notice is one JSON line, [`cpt.diagnostic/1`](../../schemas/cpt.diagnostic-1.schema.json): `at` (RFC 3339), `program`, `pid`, `level` (`warn`, `note`, `debug`), `event` (a stable name), `message` (the same sentence, without the `cpt: ` before it), and `run` (`CPT_RUN`) and `compartment` when known.
- **`CPT_LOG=debug`** adds `debug` lines: the start and end of each `cpt loop run` (`loop.run`) and what an `intake poll` round found (`intake.poll`). Sessions do not inherit it.
- Programs built on cpt write the same form through `cpt_client::diag` (`Diag::new("cpt-ops").warn(event, message)`).

Unchanged: a command's error (`cpt: <message>` and the `cpt.error/1` line), every answer on stdout, the screens of `cpt start` and `cpt work review`, a hook's answer to its agent, and `cpt-eval`'s progress.

## What to change

- A program that reads cpt's **stderr as text** when stderr is a pipe or a file (searching for `cpt: ...` sentences) now finds JSON lines for warnings and notices. Read each line as JSON and take `message` (lines that are not JSON, and the `cpt.error/1` line, are as before); or match on `event`, which does not change with the wording. Programs that call cpt through `cpt_client` read only the `cpt.error/1` line and need no change.
- A log viewer that showed these lines to a person should show `message`.
- A notice that was several `eprintln!` lines of one thought is now one message with line feeds in it (the text to add to `connections.toml` that `cpt connectors` and `cpt llms` print).

See [operations.md](../operations.md#warnings-and-notices-on-stderr-cptdiagnostic1-cpt_log).
