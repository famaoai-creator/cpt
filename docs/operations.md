# Operations Guide

Reference for setting up, operating, and troubleshooting CPT day to day. Run `cpt help <command>` for exact CLI flags.

## Initial Setup

If you already know what you want done, start with `cpt do` ([Start from what you want done](reference/start.md)). To walk through every mechanism manually, see [Getting Started](getting-started.md). `cpt guide` works even before a managed tree or compartment exists; pass `--compartment <c>` (and `--kit <name>`) once set up.

1. Review [managed tree layout and labels](reference/access.md#layout) and create one compartment per client or project.
2. Add [one-way agreements](reference/access.md#agreement) only where sharing is required; verify both allowed and denied paths with `cpt check`.
3. Restrict [`allow`](reference/network.md#allow) to needed connections, check [isolation limits](reference/agents.md#limits), and start work via [`cpt run`](reference/agents.md#run).
4. Before delegating decisions, review [autonomy rules and controls](reference/autonomy.md#policy) and start in `shadow` mode.

## Daily Checks

| Question | First command | Reference |
|---|---|---|
| Which compartment owns a path? | `cpt which <path>` | [Ownership & access rules](reference/access.md#rules) |
| What is waiting on me? | `cpt queue` | [Questions & answers](reference/queue.md#ask) |
| Which work items need action? | `cpt work list` (`--status delivered` for reviews) | [Running & reviewing work](reference/work.md#run-work) |
| Where is a matter stuck? | `cpt matter list` | [Processes & transitions](reference/process.md#matter) |
| Did a connector write finish? | `cpt act list` | [Settling unknown writes](reference/process.md#act) |
| What did autonomy rules decide? | `cpt autonomy digest` | [Autonomy delegation](reference/autonomy.md) |
| Is the audit log intact? | `cpt audit verify` | [Audit log](reference/access.md#audit) |
| Which external MCP grants are active? | `cpt mcp grants` | [External client MCP bridge](changes/external-client-mcp-bridge.md) |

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

## Quick Troubleshooting

| Symptom | Check first |
|---|---|
| Person-only command refused | `cpt caller` (if `unclear`, check `.cpt-root.toml`, `.cpt` permissions/type, or OS parent inspection) |
| Autonomous runs stopped after config edit | `cpt ext status`, review diffs, then `cpt ext accept` |
| Content held or flagged before action | `cpt filter list` (and `cpt filter pass <c> <sha256> --reason "..."` at a terminal if safe) |
| Compartment or rule paused unexpectedly | `cpt hold list` and `cpt autonomy doubtful` |
| Unexpected model spend or blocked budget | `cpt cost --by compartment,month` (check `total.complete` and `total.unpriced`) |
| Need to revoke external AI MCP access | `cpt mcp revoke <id>`, `cpt mcp revoke --compartment <c>`, or `cpt mcp revoke --all` |

For historical changes, limits, signal exit codes (`130`), and upgrade steps, see [docs/changes/](changes/README.md) and [legacy migration notes](changes/legacy-migration-notes.md).

## Feature Reference

- [Guided entry (`cpt do`) & `start.toml`](reference/start.md)
- [Compartments, agreements, provenance & audit log](reference/access.md)
- [Starting agents & isolation limits](reference/agents.md)
- [Documents, audio & image tools](reference/media.md)
- [Visual / window / camera capture](reference/visual-capture.md)
- [Connections & tool permissions](reference/network.md)
- [Work items, intake, Scout & loops](reference/work.md)
- [Autonomy delegation & controls](reference/autonomy.md)
- [Questions, messaging & retention](reference/queue.md)
- [Matters, processes, connector actions (`act`) & kits](reference/process.md)
- [Filters, judgments, knowledge & decisions ledger](reference/records.md)
- [Agenda, typed definitions & devices](reference/agenda.md)
- [MCP server, memory, connectors & secrets](reference/connections.md)
- [Expiry, handover, backup, restore & budgets](reference/lifecycle.md)

## Architecture & Development

[Core model](core-model.md) · [Core surface contract](core-surface.md) · [Extending CPT](extending.md) · [JSON Schemas](../schemas/) · [Formal models](formal/README.md) · [Full docs hub](README.md)
