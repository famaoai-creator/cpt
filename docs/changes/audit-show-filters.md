# `cpt audit show` filters by launch, tool, refusal and day

## Before

`cpt audit show` took `--agreement <id>` and `-n N` only; anything else meant reading the whole log through `grep`. It read every line into memory.

## Now

```sh
cpt audit show [--agreement <id>] [--run <id>] [--tool <name>] [--denied] [--since YYYY-MM-DD] [-n N] [<dir>]
```

- `--run` one launch, `--tool` the lines of one tool (as the log names it, for example `Bash` or `cpt gate`), `--denied` the refusals (`allowed` is false), `--since` that day (UTC) and later. Conditions combine; `-n N` is the last N lines that match.
- Lines are streamed: the log is not held in memory.

## What stops passing

- `-n` above 100000 is a usage error (`-n takes at most 100000`). Leave `-n` out to read everything.
- An argument that starts with `-` and is not one of the flags above is a usage error; it was taken as the folder before.
- `--run` must be an id, `--tool` one line of at most 128 characters without control characters, `--since` a date `YYYY-MM-DD`.

See [reference/access.md](../reference/access.md).
