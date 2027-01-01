# cpt Recipes (for AI agents)

Written for an AI agent to execute. Each recipe lists preconditions, human-only steps, exact commands, and a verification command with its expected exit code.

To explain a result or ask for a human-only step, see [answering-people.md](answering-people.md).

Conventions:
- `<ROOT>`: the directory containing `.cpt-root.toml`.
- `<COMP>`: a compartment name. A compartment is a directory under `<ROOT>` that contains `.label.toml`.
- `<SRC>`: an unmanaged source path (outside `<ROOT>`), e.g. `~/source/<repo>`.
- `cpt check` exits 0 when allowed, 1 when denied, 2 on error.
- Outside-session commands (`cpt new`, `cpt close`, `cpt share`, `cpt release`, `cpt intake schedule install`) are run by a person in a terminal (or a console granted via `cpt console grant`), or by a live `autonomy.toml` rule the person wrote (`new`, `close`, `share`, `release`, `schedule`). Inside a `cpt run` session they always fail with `people_only` — do not attempt them from inside an agent session.
- `cpt run` starts a session, so it works only outside one: inside a cpt session (`CPT_SESSION` set) it fails with `people_only`. If you are already running under `cpt run`, skip the run step and do the work in this session.
- `cpt run` without `-p` is interactive. For a non-interactive run, use `cpt run -- -p "<prompt>"`.

## Setup (once, human)

```sh
mkdir -p <ROOT> && touch <ROOT>/.cpt-root.toml
cd <ROOT> && cpt new <COMP>      # person in a terminal, or live `new` rule. Creates <COMP>/.label.toml, inbox/, work/, out/, share/, knowledge/
```

`cpt new` writes a label with an empty `allow` list. To let the agent use Claude Code, a person adds `allow = ["claude"]` to `<ROOT>/<COMP>/.label.toml`.

A label written by hand also works (tested), but it creates no folders. A person then runs:
```sh
mkdir -p <ROOT>/<COMP>/inbox <ROOT>/<COMP>/work <ROOT>/<COMP>/out <ROOT>/<COMP>/share
```
Minimal label:
```toml
compartment = "<COMP>"
allow = ["claude"]
```

## Decision table

| Goal | Recipe | Agent access to the data |
|---|---|---|
| Read unmanaged code, no copy | R1 | read: yes, write: no |
| Read confidential originals, no edits | R2 | read: yes (`inbox/`), write: no |
| Read and edit a copy | R3 | read+write (`work/`) |
| Protect repos in place | R4 | read+write inside own compartment |
| Share read-only reference to all | R5 | read: yes (`common/`), write: no |
| Give another compartment specific files | R6 | owner side: read+write; reader side: read only (file tools only) |
| Verify before running | R7 | none (dry run) |

---

## R1: Analyze an unmanaged source path (read-only)

Use when: the source is local, non-confidential, and must not be copied. `<SRC>` is outside `<ROOT>`.

Preconditions:
- Setup is done: `<ROOT>/<COMP>/.label.toml` exists.

Steps:
1. `cd <ROOT>/<COMP>`
2. Verify read: `cpt check --as <COMP> read <SRC>/<file>` → exit 0, reason `unmanaged path`.
3. Verify write is denied: `cpt check --as <COMP> write <SRC>/<file>` → exit 1.
4. Run: `cpt run -- -p "Read <SRC>. Write the report to work/reports/<name>.md only."`
5. Read the report from `<ROOT>/<COMP>/work/reports/`.

Notes:
- The agent can read `<SRC>` with file tools and with shell commands.
- Nothing from `<SRC>` is tagged with provenance or isolated from other compartments.

---

## R2: Analyze confidential originals (inbox, read-only)

Use when: the files are confidential and must not change.

Preconditions:
- Setup is done.

Human-only steps:
- Person copies originals into `<ROOT>/<COMP>/inbox/`.

Steps:
1. Verify: `cpt check --as <COMP> read <ROOT>/<COMP>/inbox/<file>` → exit 0.
2. Verify: `cpt check --as <COMP> write <ROOT>/<COMP>/inbox/<file>` → exit 1.
3. `cd <ROOT>/<COMP> && cpt run -- -p "Read inbox/. Write results only to work/reports/."`

Optional (human-only): automatic work items on drop.
A person adds to `<ROOT>/<COMP>/.label.toml`:
```toml
[intake.docs]
kind = "drop"

[recipe.analyze]
on       = ["docs"]
goal     = "Analyze {path} and summarize the key findings"
artifact = ["work/reports/{sid}.md"]
```
Then:
- `cd <ROOT> && cpt intake status` → the item with `"source": "docs"` shows `"armed": true` and `"missing": []`.
- Person drops files into `<ROOT>/<COMP>/inbox/docs/` (plain files only; symlinks and dot-names are ignored).
- `cd <ROOT> && cpt intake poll --now --no-run` → opens works for the new files. Omit `--no-run` only if the recipe has a `run` role (it does not in this example, so it is harmless either way).

---

## R3: Analyze and edit a copy (work)

Use when: the agent must build, test, or edit the code.

Preconditions:
- Setup is done.

Steps:
1. `mkdir -p <ROOT>/<COMP>/work`
2. Copy: `cp -R <SRC> <ROOT>/<COMP>/work/<repo>` (or `git clone <SRC> <ROOT>/<COMP>/work/<repo>`).
3. Verify: `cpt check --as <COMP> write <ROOT>/<COMP>/work/<repo>/<file>` → exit 0.
4. `cd <ROOT>/<COMP> && cpt run -- -p "Work in work/<repo>. Run the tests and report failures."`

---

## R4: Make a source tree itself managed (in place)

Use when: repos under `<SRC>` must be isolated without copying.

Here `<ROOT>` is the directory that gets `.cpt-root.toml`. It can be `<SRC>` or a parent of it. Each repo that should be its own compartment is a directory under `<ROOT>` with its own `.label.toml`.

Human-only steps:
- Person runs `touch <ROOT>/.cpt-root.toml`.
- Person writes `<ROOT>/<repo>/.label.toml` (a label is a person's file; sessions cannot write it):
  ```toml
  compartment = "<repo>"
  allow = ["claude"]
  ```
  `<repo>` is the compartment name. It must be unique under `<ROOT>`.

Verify (agent can run these):
1. `cd <ROOT>/<repo> && cpt run --print` → exit 0. Output `notes` contains `read+write: <ROOT>/<repo>`.
2. `cpt check --as <repo> write <ROOT>/<repo>/<file>` → exit 0.
3. Directory with no label under `<ROOT>`, e.g. `<ROOT>/scratch/x`: `cpt check --as <repo> read <ROOT>/scratch/x` → exit 1 (not readable).

Notes:
- Directories under `<ROOT>` with no `.label.toml` are unreadable and unwritable by every session. Add a label or move them out.
- A compartment nested inside another compartment needs the outer label to list it in `inner = ["<name>"]`. A person writes that line.

---

## R5: Reference material for all compartments (common)

Use when: coding standards, templates, or shared docs.

Human-only steps:
- Person creates `<ROOT>/common/.label.toml` containing `compartment = "common"`, and places files there.

Verify:
- `cd <ROOT> && cpt check --as <COMP> read <ROOT>/common/<file>` → exit 0.
- `cd <ROOT> && cpt check --as <COMP> write <ROOT>/common/<file>` → exit 1.

---

## R6: Share specific files with another compartment (agreement)

Use when: `<OWNER>` discloses files to `<READER>` only. `<READER>` must not pass them to a third compartment.

Human-only steps:
- Person creates the folder if missing (`mkdir -p <ROOT>/<OWNER>/share/<READER>`) and places files in it. Sessions cannot write there.
- Person writes the agreement in `<ROOT>/.cpt-agreements.toml`:
  ```toml
  [[agreement]]
  id     = "<id>"
  owner  = "<OWNER>"
  reader = "<READER>"
  path   = "share/<READER>"
  until  = "2027-03-31"   # optional, UTC, inclusive
  ```
  Use `path = "."` to disclose all of `<OWNER>`.

Verify (run from `<ROOT>`, because the agreements file is read from there):
- `cd <ROOT> && cpt agreement list` → lists `<id>`.
- `cd <ROOT> && cpt check --as <READER> read <ROOT>/<OWNER>/share/<READER>/<file>` → exit 0, reason mentions the agreement.
- `cd <ROOT> && cpt check --as <READER> write <ROOT>/<OWNER>/share/<READER>/<file>` → exit 1.

Notes:
- The reader has file tools only (`Read`, `Grep`, `Glob`), not shell. `cpt run --print` shows this as `read only ... Read tool only, not the shell`.
- Files the reader writes after reading carry `derived_from` (provenance). Another compartment cannot read them unless the agreement from the original owner allows it. Removing the mark requires `cpt release` (a person at a terminal, or a live `release` rule with keys).
- Agreements are one-way. For a reply, write a second agreement in the other direction.

---

## R7: Dry run (no LLM, no changes)

Use before any run, or to debug access.

- Single path: `cpt check --as <COMP> read|write <path>` → exit 0 allowed, 1 denied. Run from inside `<ROOT>`.
- Full plan: `cd <ROOT>/<COMP> && cpt run --print` → JSON with `notes` (what is readable and writable), `settings` (hooks, permissions, sandbox), and `args`. Exit 0.
- Label validity: `cd <ROOT> && cpt intake status` → exit 0 even when a label does not parse; check that no row has `label_error`.

Checklist before a real run:
1. `cpt check` on the target paths returns the expected exit codes.
2. `cpt run --print` shows the expected `read+write` and `read only` lines.
3. Then run `cpt run -- -p "<prompt>"` (or interactive `cpt run`, human-only).
