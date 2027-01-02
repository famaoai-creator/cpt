# Operations Guide

Reference for setting up, operating, and troubleshooting CPT day to day. Run `cpt help <command>` for exact CLI flags.

## Initial Setup

For [personal devices](reference/agenda.md#device), run `cpt new self --personal` in the managed root, then `cpt guide` and `cpt device list`. Review the source and receiving labels before capturing. Check `cpt device status` and `cpt intake status` first. The [Console](../projects/console/README.md) settings home shows declared routes and manual recipes.

Run `cpt connectors setup self --interactive` from a managed tree to review detected MCP servers and grant access to selected connectors. Replace `self` with the intended compartment. See [connector diagnostics and recovery](reference/connections.md#コネクタの初期設定と診断).

For a personal Chrome, Edge or Chromium profile, run `cpt-browser setup` from the managed tree. Follow the [Browser Bridge instructions](../projects/browser/README.md) to load the extension and review changes.

For multiple compartments, [check kit setup and agreement directions with a template](../projects/workflow/README.md#区画とキットの構成を診断する).

If you already know what you want done, start with `cpt do` ([Start from what you want done](reference/start.md)). To walk through every mechanism manually, see [Getting Started](getting-started.md). `cpt guide` works even before a managed tree or compartment exists; pass `--compartment <c>` (and `--kit <name>`) once set up.

1. Review [managed tree layout and labels](reference/access.md#layout) and create one compartment per client or project.
2. Add [one-way agreements](reference/access.md#agreement) only where sharing is required; verify both allowed and denied paths with `cpt check`.
3. Review [optional LLM adoption](reference/network.md#adoption). Restrict [`allow`](reference/network.md#allow) to needed connections, check [isolation limits](reference/agents.md#limits), and start work via [`cpt run`](reference/agents.md#run).
4. Before delegating decisions, review [autonomy rules and controls](reference/autonomy.md#policy) and start in `shadow` mode.

## External work sessions

Before pausing open work, use [work_checkpoint](reference/work.md) when available. Check the saved context on resume. The [Desk plan](../projects/desk/README.md) ranks candidates without dispatching them. On rework, consult `past_attempts` and the latest reviewer feedback. Use `cycle_dependencies` to inspect circular waits. Enable `recheck_waits = true` in Desk settings for scheduled status checks.

Each scope read and `cpt mcp grants` checks the remaining grant lifetime. During the last 20% (at most one hour), `renewal.preview_args` gives an argument array that a person or an operator program outside sessions can preview with `cpt` in the original managed tree. The preview preserves compartment, role, destination, mode and duration. Confirm that these are still appropriate and supply the original client, server name and token storage choices when applicable. Keep `--dry-run` for the preview; `people_only` there means only the person can issue or apply the replacement. Reconnect and verify the new scope. This check runs on reads, with no background timer.

For stateful browser or GUI operations, check `scope_status.capabilities` and follow [external connector sessions](changes/external-connector-sessions.md). A successful MCP exchange can report an unknown action outcome. Verify it before settlement and never replay it automatically.

With a scoped external MCP connection, start with [`briefing`](changes/external-work-briefing.md) when listed. Use [search and compact views](changes/external-work-search-and-holds.md) to find a task by goal. When advertised, [all_terms](changes/work-search-improvement-loop.md) matches separated words. Check search_hint before choosing a row. A single visible result can be part of a larger set. The [attention order](changes/external-briefing-attention-order.md) puts delivered work awaiting review and stuck work before other active work. Follow `next_offset` with the same filters and order; use `order: "newest"` for the previous order. With a known id, go straight to `resume({"id":"w1","compact":true})` to check evidence and the next step. If an action returns `held`, stop and recheck after the hold is lifted. A delivered item still awaits independent review. For oversized responses, use the [recovery arguments](changes/external-work-detail-checks.md) to request a smaller page. Confirm the full goal before acting on a truncated preview. Use `scope_status` for connection diagnostics.

For a trusted local client roster, see [client compartment management](../projects/workflow/README.md#顧客別の区画管理). The scheduled check opens monthly preparation Work only for enrolled, active compartments. Review [internal read routes](reference/autonomy.md#agreement-link) separately.

## Daily Checks

| Question | First command | Reference |
|---|---|---|
| Is anything wrong at all? | `cpt status` | [One answer for every check](#one-answer-for-every-check-cpt-status) |
| Which compartment owns a path? | `cpt which <path>` | [Ownership & access rules](reference/access.md#rules) |
| What is waiting on me? | `cpt queue` | [Questions & answers](reference/queue.md#ask) |
| Which work items need action? | `cpt work list` (`--status delivered` for reviews) | [Running & reviewing work](reference/work.md#run-work) |
| Where is a matter stuck? | `cpt matter list` | [Processes & transitions](reference/process.md#matter) |
| Did a connector write finish? | `cpt act list` | [Settling unknown writes](reference/process.md#act) |
| What did autonomy rules decide? | `cpt autonomy digest` | [Autonomy delegation](reference/autonomy.md) |
| Is the audit log intact? | `cpt audit verify` | [Audit log](reference/access.md#audit) |
| Which external MCP grants are active? | `cpt mcp grants` | [External client MCP bridge](changes/external-client-mcp-bridge.md) |

## One Answer for Every Check (`cpt status`)

`cpt status [--json] [<dir>]` makes the checks below in one run and exits `1` if one is not well. Each item says what was found (`reason`) and the command to run next (`next`). At a terminal it prints one line per check; otherwise (or with `--json`) it prints [`cpt.status/1`](../schemas/cpt.status-1.schema.json), so a monitor can run it. It takes no lock, mends nothing, records nothing and tells the person nothing.

| Item | What is looked at | Next when it is not well |
|---|---|---|
| `config`, `state` | cpt's two folders are known, and are folders if they exist | set `CPT_CONFIG_DIR` / `CPT_STATE_DIR` (or `HOME`) |
| `extensions` | the operator's files are as the person accepted them | `cpt ext status`, `cpt ext changes` (what changed, item by item), then `cpt ext accept` |
| `loops` | no loop of `loops.toml` is stalled, and each loop's record reads | `cpt loop status` |
| `loop-watch` | the watch that tells a stalled loop is installed and runs | `cpt loop watch schedule install` |
| `tree` | the folder is in a managed tree (the items below need one) | `cd` into the tree |
| `labels` | every `.label.toml` reads | `cpt label show` |
| `audit` | the open segment of the audit log verifies (what `cpt run` checks before a launch; the whole chain is `cpt audit verify`) | `cpt audit verify` |
| `index` | the log's index reads as a database (behind the log is fine) | `cpt audit verify` |
| `intake` | no source is stalled, and each can run | `cpt intake status` |
| `backups` | every place a label gives a period (`every`) has a generation no older than twice that period | `cpt backup list` |

- It is not for an agent session (`people_only`): it names every compartment's loops, sources and places.
- Like every cpt command it first decides whether a session calls it, which reads the tree's launches through the index. That step takes new log lines into the index, and writes a damaged index again from the log (below); the checks themselves read only. SQLite may keep its `-wal`/`-shm` files beside `index.db` while it is read.
- When cpt cannot tell whether a session calls (the launches do not read, usually because the log does not verify), it reports `caller`, `audit` and `index` only, which name no compartment, and exits `1`.

## Exit Codes & Error Handling (`cpt.error/1`)

When stderr is not a TTY (or `CPT_OUTPUT=json`), errors emit a JSON line `{"schema":"cpt.error/1","error":"...","kind":"..."}` on stderr.

| `kind` | Exit | Meaning & next action |
|---|---|---|
| `people_only` | `1` | Caller is inside a session or lacks terminal/console authority. Stop retrying and hand the exact command to a person at a terminal (or check for a delegating rule). |
| `refused` | `1` | Label, provenance, filter, hold, or autonomy policy denied the action. Check `cpt check`, `cpt hold list`, or `cpt filter list`. |
| `gate` | `1` | Operator gate (`gate.toml`) refused the call. Inspect gate policy. |
| `budget` | `1` | Monthly compartment budget reached or unpriced model encountered. Run `cpt cost --by compartment,month`. |
| `usage` | `2` | Invalid flags or request payload. Run `cpt help <command>`. |
| `not_found` | `2` | Named compartment, work item, path, or resource does not exist. |
| `audit_log` | `2` | Audit log cannot be verified or written. Run `cpt audit verify`. |
| `error` | `2` | Execution failure (I/O, missing binary, timeout, etc.). |

Signal interrupts (`SIGINT`, `SIGTERM`, `SIGHUP`) perform graceful shutdown and exit `130`.

The programs built on cpt that end through `cpt_client::finish` (`cpt-ops`, `cpt-console`, `cpt-desk`, `cpt-companion`) use the same contract: the message on stderr, the `cpt.error/1` line after it when stderr is not a TTY (or `CPT_OUTPUT=json`), exit `1` for a refusal cpt gave them (`people_only`, `refused`, `gate`, `budget`) and `2` for everything else. A failure cpt did not classify for them is `error`.

A failed MCP tool call carries the same `kind` beside its text: `result._meta["cpt/kind"]` (both `cpt mcp` and `cpt mcp --external`). A call cpt crashed on leaves one `crashed` line in the audit log (the tool's name, never its arguments) and answers its `seq` in `result._meta["cpt/audit_seq"]`; find it with `cpt audit show --tool "cpt mcp"`.

## Warnings and Notices on stderr (`cpt.diagnostic/1`, `CPT_LOG`)

What cpt says beside a command's answer and its error (a warning, a notice of what it did) goes to stderr in one of two forms:

- **At a terminal:** the sentence, `cpt: <message>`.
- **Anywhere else** (a log file, a scheduler, an MCP host; or `CPT_OUTPUT=json`): one JSON line per message, [`cpt.diagnostic/1`](../schemas/cpt.diagnostic-1.schema.json):

  ```json
  {"schema":"cpt.diagnostic/1","at":"2026-12-24T03:10:00Z","program":"cpt","pid":4711,"level":"warn","event":"mcp.audit","message":"mcp: a refusal is not in the audit log: ...","run":"run-1798081800-4711","compartment":"company-a"}
  ```

  `at` is UTC. `pid` tells the lines of several processes on one stream apart (several connectors of one agent share its stderr). `run` is there when the process runs in a launch (`CPT_RUN`), `compartment` when the line is about one. `event` is a stable name to search for; the words of `message` may change. `level` is `warn` (something did not happen as it should; the command goes on), `note`, or `debug`.

`CPT_LOG=debug` adds `debug` lines (for example the start and end of each `cpt loop run`, and what an `intake poll` round found). Any other value, or none, is the default. A session started by `cpt run` does not inherit it (no `CPT_*` of the shell is inherited), and neither does a scheduled job unless its definition sets it: it is for the command the operator runs.

Not in this form, as before: a command's error (`cpt: <message>`, then `cpt.error/1`), the screens a person answers at a terminal (`cpt do`, `cpt work review`), and a hook's answer to its agent. Nothing is written here that the message's author did not put in it: no arguments, payloads or environment.

An io error names what was tried and the file: `cannot read /work/company-a/.cpt-label.toml: Permission denied (os error 13)`.

## Updating cpt While It Keeps Running

For an installation whose loops run by themselves, and whose cpt is built again and again (for example, cpt improving itself), declare the update once in `<config>/updates.toml` and accept it with `cpt ext accept`. `cpt update run <name>` then works through this list each time. With a live `update` rule naming it (`what = ["<name>"]`, `compartment = "*"`), a loop that runs only this command needs nobody.

| Step | What is checked | If not |
|---|---|---|
| Where it is from (`provenance`, `base`, `wait`) | The commit is on the base, its required checks passed, it was merged long enough ago, no later commit marks it bad | Waits |
| What it would do (`rehearse`) | Both versions are asked what they would do next; only what the new one would do besides counts | Not installed; the person is asked once. A later build without it goes in |
| Swap | The build is the one named (sha256); no loop is in a run; the version before is kept | Tried again at the next run |
| Right after (`start`, `settings`, `self_test`) | It starts, reads the operator's settings and drops no rule | Put back |
| At work (`watch`) | Every loop that ran well before has a good run on it; cpt puts no new hold | Put back |

After a put-back, or a build that cannot rehearse, the update is held (`update:<name>`) and the person is told once. Do not turn a check off to get past it: who decides is set by the rule, and what decides stays.

```toml
# <config>/updates.toml
[update.cpt]
target = "/opt/cpt/bin"                                # a folder: cpt and its companions go in together
provenance = ["/opt/cpt/libexec/candidate"]            # builds the base and answers cpt.update-candidate/1
provenance_sha256 = "..."
base = "main"
compartment = "ops"
start = ["{target}/cpt", "--version"]
settings = ["{target}/cpt", "autonomy", "verify"]
rehearse = ["{target}/cpt", "matter", "preview"]
watch = "30m"
```

- `rehearse` names any program that answers `{"items": [{"says": "<one line>", "hold": "<scope>"}]}` (`hold` only for what it would hold). It is run for both versions, on the operator's real settings and records, so it must only read. All of what was foreseen is in `<state>/updates/<name>.foreseen.json`.
- `watch` (1s to 24h) keeps the `cpt update run` that installed the build going until each loop has had a good run. It is still the version before, so it can put back a build that does not start. A loop counts if it ran well lately and comes round twice within the watch; the others are listed as `not_judged`. One refused start or failed run does not decide. Time the machine sleeps does not count. Holds that stood before, that the rehearsal foresaw and the person took in, or that someone placed do not count against it.
- If the run is stopped meanwhile, the next `cpt update run <name>` goes on with the watch before anything else, held or not. Give the loop that runs it a `timeout` longer than the watch.
- Only the program is put back. Records the new version wrote meanwhile stay.
- On macOS, a build without a signing identity is a new program to the system each time. It may refuse a loop's first start after the swap (`launchctl print` shows `OS_REASON_CODESIGNING`) or ask again for access to a disk.
- A kit's process changes what cpt does as much as cpt itself. Before a kit's new version replaces the one in use, run `cpt matter preview --shadow` ([replay, shadow and preview](reference/process.md#宣言を変える前に再生と影)).

## Quick Troubleshooting

| Symptom | Check first |
|---|---|
| Person-only command refused | `cpt caller` (if `unclear`, check `.cpt-root.toml`, `.cpt` permissions/type, or OS parent inspection) |
| Autonomous runs stopped after config edit | `cpt ext status`, review diffs, then `cpt ext accept` |
| Content held or flagged before action | `cpt filter list` (and `cpt filter pass <c> <sha256> --reason "..."` at a terminal if safe) |
| Compartment or rule paused unexpectedly | `cpt hold list` and `cpt autonomy doubtful` |
| Unexpected model spend or blocked budget | `cpt cost --by compartment,month` (check `total.complete` and `total.unpriced`) |
| `the audit log's index was damaged and is written again` on stderr | Nothing to do: the index is a copy of the log, the log verified, and the damaged file is kept as `.cpt/index.damaged.db`. If it repeats, check the disk. If instead the error says the log itself does not verify, run `cpt audit verify` |
| What did one launch, one tool or the gate refuse? | `cpt audit show --run <id>`, `--tool <name>`, `--denied`, `--since YYYY-MM-DD` (combine them; `-n N` for the last N that match). How often each kind was refused, without names: `cpt audit denials <compartment>` |
| A loop's or the poll's log grew large | Nothing to do: past 8 MiB the log is moved to `<log>.1` at the start of a run, and three old files are kept. Each run is one JSON line with `at` (and for a loop `run.id`, the `loop_run` of its audit line) |
| The console's page is blank or refused | `cpt-console`'s stderr has one line for each refused or failed request (status, method, path; never the key, the query or the body). `GET /api/health` with the console's key answers `{"ok":true}`, or `503` when the console must be restarted |
| Need to revoke external AI MCP access | `cpt mcp revoke <id>`, `cpt mcp revoke --compartment <c>`, or `cpt mcp revoke --all` |
| An external AI proposed shadow rules: which, and are they any good? | `cpt autonomy show` lists them, `cpt autonomy digest` how often each agreed with you; put one in effect with `cpt autonomy mode <id> live`, or take it out with `cpt autonomy remove <id>` (or do either in the console, which says who proposed it and why) |

For historical changes, limits, signal exit codes (`130`), and upgrade steps, see [docs/changes/](changes/README.md) and [legacy migration notes](changes/legacy-migration-notes.md).

For each feature's specification, kits, companion programs and architecture, see the [documentation hub](README.md).
