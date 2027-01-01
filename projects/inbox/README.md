# cpt-inbox — Thin Single-Window CLI

`projects/inbox` is a minimal operator CLI for submitting mixed executive/personal requests into CPT's personal (`personal = true`, conventionally `self`) `drop` source and letting CPT core handle deterministic `route`, read-only `classify`, receiver filters, `triage`, `dispatch`, and audit logging.

It uses only the Python standard library, [`bin/cpt_client.py`](bin/cpt_client.py) and [`bin/cpt_operator.py`](bin/cpt_operator.py), refuses to run inside CPT sessions, and never bypasses CPT core contracts.

## Setup

In your personal compartment (`self/.label.toml`):

```toml
compartment = "self"
personal = true
allow = ["codex"] # only needed when classify is set

[role.sorter]
llms = ["codex"]
write = []
shell = false
connections = []

[intake.inbox]
kind = "drop"
classify = "sorter" # optional AI fallback for unmatched items

[[intake.inbox.route]]
to = "company-a"
field = "/from"
domains = ["a.example"]

[[intake.inbox.route]]
to = "company-b"
field = "/text"
any = ["company-b", "beta"]
```

In each company compartment (`company-b/.label.toml`):

```toml
compartment = "company-b"

[intake.from-me]
kind = "routed"
from = "self/inbox"
about = "Company B operations and contracts"
# classified = "auto" # optional; default is propose (human confirms)
```

Optional operator settings in `<config>/ext/inbox.toml` (accepted via `cpt ext accept`):

```toml
cpt.scopes = ["*"]

personal = "self"
# source = "inbox"         # auto-discovered when only one drop source exists
default_poll = true
default_no_run = false

[aliases]
a = "company-a"
b = "company-b"
```

## Usage

```sh
# Submit plain text / Markdown (auto-named, put + poll)
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree put "Check beta Q3 invoice"

# Submit structured request for domain routing
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree put --from alice@a.example --subject "Invoice" "Please review"

# Submit from file or stdin, or bypass routing with --to <company-or-alias>
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree put --file memo.md --no-run
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree put --to b --stdin < note.md

# Check pending dispatch / held items, decide, inspect triage and status
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree pending
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree dispatch self/inbox/<sid> b
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree dispatch self/inbox/<sid> --keep
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree triage me
python3 projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree status
```

Add `--json` to any subcommand for schema-validated machine output (`cpt.inbox-put/1`, `cpt.inbox-pending/1`, `cpt.inbox-dispatch/1`, `cpt.inbox-triage/1`, `cpt.inbox-status/1`).

Convenience shell alias:

```sh
alias ask-cpt='python3 /abs/path/to/projects/inbox/bin/cpt-inbox.py /abs/path/to/cpt /abs/path/to/tree'
```

## Notes

- When `put` succeeds but the subsequent `poll` fails, `cpt-inbox` exits `1` (not `2`), reports `put: ok` and `poll: failed`, and prints the exact retry command (`cpt intake poll --compartment <target>`).
- Alias resolution never overrides an exact existing compartment name returned by `cpt intake status`.
- An unaccepted `<config>/ext/inbox.toml` fails closed; a missing file cleanly falls back to defaults.
