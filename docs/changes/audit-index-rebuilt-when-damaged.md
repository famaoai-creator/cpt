# A damaged index of the audit log is written again by itself

## Before

When `.cpt/index.db` was damaged (not a database any more, or failing SQLite's integrity check), every command that reads launches failed with `the audit log's index is damaged` until a person ran `cpt audit verify`.

## Now

The command that meets the damage verifies the log, and if it verifies, builds the index again from it, once, under the index's lock. It says so on stderr:

```text
cpt: the audit log's index was damaged and is written again from the log, which verifies; the damaged file is kept as <tree>/.cpt/index.damaged.db
```

- The index is only a copy of the log. If the log does **not** verify, nothing is replaced and the error stays, pointing at `cpt audit verify`.
- If the rebuild fails, the error stays as before.
- No line is added to the audit log for the rebuild (the log's lock is never taken while the index is held; see the model [docs/formal/audit/index_repair.py](../formal/audit/index_repair.py)). The stderr line and the kept file are the trace.
- Related: a poll that cannot add its line to the audit log now says so in its outcome (`unrecorded` in `cpt.intake-poll/1` sources) and on stderr, and a gate refusal that cannot be recorded says so in its reason. Neither changes what was decided.
