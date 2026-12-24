# `cpt status`: one answer for "is anything wrong?"

## Before

Finding out whether an installation was well took a command per area (`cpt audit verify`, `cpt loop status`, `cpt intake status`, `cpt backup list`, `cpt ext status`, ...), and a monitor had nothing single to run.

## Now

`cpt status [--json] [<dir>]` makes the checks in one run: cpt's folders, the operator's files, loops and their watch, labels, the audit log's open segment, its index, intake sources and backups. Each item has `ok`, a one-line `reason` and the command to run `next`. It exits `1` if any item is not well.

- At a terminal it prints one line per check; otherwise, or with `--json`, [`cpt.status/1`](../../schemas/cpt.status-1.schema.json).
- It calls the functions the other commands use and changes no state: no lock, no repair, no record, nothing told to the person. (Deciding whether a session calls reads the launches through the index, as for every cpt command; that step may bring the index up to date.)
- It is the person's (and a monitor's): an agent session is refused (`people_only`).
- `status` is in the stable surface ([core-surface.md](../core-surface.md)); read items by `name`, more may be added.

The table of items is in [operations.md](../operations.md#one-answer-for-every-check-cpt-status).
