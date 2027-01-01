# CPT — Compartment-Based Control Plane for AI Agents

CPT isolates AI agent work by **compartment** (one directory per client or project under a `.cpt-root.toml` tree). Folders carry ownership labels (`.label.toml`), cross-compartment sharing uses explicit one-way agreements (`.cpt-agreements.toml`), provenance tags follow disclosed data, and every decision and result is recorded in a hash-chained audit log (`.cpt/audit.jsonl`).

[AI Recipes](docs/recipes.md) · [Docs Hub](docs/README.md) · [Operations](docs/operations.md) · [Core Surface](docs/core-surface.md) · [Schemas](schemas/) · [5-Minute Demo](#demo) · [Changes](docs/changes/)

## First Check: Identify Your Execution Context

Run `cpt caller` (or check `$CPT_SESSION`) before issuing commands.

| Context | How to detect | Allowed actions | Do NOT attempt |
|---|---|---|---|
| **Inside a `cpt run` session** | `CPT_SESSION` set or `cpt caller` → `session: true` | Read/write inside your compartment's `work/`, read `common/` and agreed shares, use `cpt` MCP tools (`work_*`, `decisions`, `read`, `ask_person`, etc.) | `people_only` commands (`cpt run`, `cpt new`, `cpt ext accept`, `cpt console grant`, `cpt label set`, `cpt release`, `cpt work review` without `--auto`). They always fail with `kind: "people_only"`. |
| **External MCP bridge (`cpt mcp --external`)** | `CPT_EXTERNAL_GRANT` set (see [SKILL.md](.agents/skills/cpt/SKILL.md)) | Call `scope_status` first. Use **Bridge 2** tools when `direct_egress_allowed: true`, or **Bridge 1** (`delegate` / `do_plan`) when data cannot leave directly. | `people_only` commands (`CPT_EXTERNAL_GRANT` never grants person authority), bypassing refusals via direct disk reads, or retrying `answer_withheld: true`. |
| **Outside a session** (operator shell or external AI) | `cpt caller` → `session: false` | Safe read-only checks (`cpt guide`, `cpt do --what ... --json`, `cpt check`, `cpt ext status`, `cpt work list`, `cpt queue`, `cpt audit verify`, `cpt mcp grants`). Mutating commands work if a human is at the terminal, a `cpt console grant` is active, or a live `autonomy.toml` rule delegates them. | Guessing a compartment name when multiple exist, bypassing `cpt check` by reading other compartments directly, or running `cpt ext accept` without human review. |
| **Repository contributor / integrator** | Editing this repo | Follow [AGENTS.md](AGENTS.md), [development-policy.md](docs/development-policy.md), and [core-surface.md](docs/core-surface.md); validate with `schemas/` and `docs/formal/check_all.py`. | Putting tool-specific logic in `src/`, appending release notes to this README, or modifying `docs/core-surface.md` without matching schemas/tests. |

## CLI Contract at a Glance

- **Exit codes**: `0` success · `1` refused / denied / gate / budget / `people_only` / failed turn · `2` error (`usage`, `not_found`, `audit_log`, `error`) · `130` interrupted (graceful shutdown completed).
- **JSON output**: structured commands emit `{"schema": "cpt.<name>/<N>", ...}` on stdout (see [schemas/](schemas/)). When stderr is not a TTY (or `CPT_OUTPUT=json`), errors append `{"schema": "cpt.error/1", "error": "...", "kind": "..."}` on stderr.
- **Discovery commands**: `cpt guide [--compartment <c>] [--kit <name>]` (read-only setup diagnosis) · `cpt do --what "<goal>" [--file <f>] --json` (read-only task plan returning `stage` and `plan_sha256`) · `cpt caller` · `cpt help <command>`.

## Quick Routing

| Task | Read this |
|---|---|
| Execute standard workflows as an AI agent | [AI Agent Recipes](docs/recipes.md) |
| Plan or launch work from natural language (`cpt do`) | [docs/reference/start.md](docs/reference/start.md) |
| Walk through creating and accepting a first work item | [Getting Started](docs/getting-started.md) |
| Answer a person's question about CPT | [Answering a Person](docs/answering-people.md) |
| Diagnose state, errors, holds, filters, or costs | [Operations Guide](docs/operations.md) |
| Browse all specs, kits, companion programs, and drafts | [Docs Hub](docs/README.md) |
| Connect an external AI via scoped MCP (`cpt mcp --external`) | [SKILL.md](.agents/skills/cpt/SKILL.md) · [external-client-mcp-bridge.md](docs/changes/external-client-mcp-bridge.md) |
| Connect an external AI via legacy MCP or local runner | [MCP setup](projects/cpt-ai/mcp/SETUP.md) · [cpt-ai](projects/cpt-ai/README.md) |
| Contribute code to this repository as an AI agent | [AGENTS.md](AGENTS.md) · [development-policy.md](docs/development-policy.md) |
| Manage setup and reviews via GUI | [Console](projects/console/README.md) |
| Adopt repeatable business workflows | [Kits by goal](docs/README.md#kits) · [Desk](projects/desk/README.md) |

## Files & Authority Matrix

| File / Path | Owner | Who may modify | Approval / Note |
|---|---|---|---|
| `.cpt-root.toml` | Managed tree root | Human (tree setup) | Everything below must belong to a compartment |
| `<c>/.label.toml` | Compartment `<c>` | Human, `label` rule, or `cpt label edit` | Sets `allow`, roles, devices, expiry; capped at `1 MiB` |
| `.cpt-agreements.toml` | Managed tree root | Human | One-way read grants (`owner` → `reader`, scoped `path`) |
| `<config>/connections.toml` | Operator | Human or `cpt config put` | Requires `cpt ext accept` before autonomous runs resume |
| `<config>/autonomy.toml` | Operator | Human (`cpt autonomy init` / `check`) | Never self-modifiable by rules; start new rules in `shadow` |
| `<root>/.cpt/audit.jsonl` | Core (append-only) | CPT only | Hash-chained; verify with `cpt audit verify` |

## Install

Requires Rust and Cargo. From the repository root:

```sh
cargo install --locked --path .
cpt --version
```

On Linux, live CPAL audio is opt-in: install the ALSA dev headers and `pkg-config` (Ubuntu: `libasound2-dev pkg-config`) and add `--features cpal-alsa`.

<a id="demo"></a>

## 5-Minute Verification Demo (No AI Login Required)

Run all three steps in one macOS/Linux shell to verify compartment isolation and one-way agreements:

```sh
# 1. Two compartments — read denied before agreement
demo=$(mktemp -d) && cd "$demo" || exit 1
mkdir -p company-a/share/company-b company-b
touch .cpt-root.toml
echo 'compartment = "company-a"' > company-a/.label.toml
echo 'compartment = "company-b"' > company-b/.label.toml
file=company-a/share/company-b/info.txt
echo 'sample' > "$file"
cpt check --as company-b read "$file"   # exit 1, decision.allowed = false

# 2. Add one-way agreement — read allowed
cat > .cpt-agreements.toml <<'TOML'
[[agreement]]
id = "demo"
owner = "company-a"
reader = "company-b"
path = "share/company-b"
TOML
cpt check --as company-b read "$file"   # exit 0, decision.allowed = true, agreement = "demo"

# 3. Write remains denied
cpt check --as company-b write "$file"  # exit 1, decision.allowed = false
```

`cpt check` never modifies files. Return with `cd -` (the demo stays in `$demo`).

## Common Pitfalls for Agents

- **Do not retry `people_only` errors inside a session.** Return the exact command for the human to run in their terminal (or verify whether a live `autonomy.toml` rule exists).
- **Never guess a compartment.** Use the current directory's compartment, explicit `--compartment`, or ask the user when multiple exist.
- **Role labels with `write` require `shell = false`.** Sandboxes restrict shells to the compartment root, not subfolders.
- **Check `cpt run` vs. direct shell.** Commands run outside `cpt run` are not intercepted by hooks; proxy-based egress enforcement in `cpt::boxed` applies only to the [macOS sandbox](docs/egress-enforcement.md#limits).
- **Provenance follows disclosed data.** Summarizing or copying agreed files carries origin tags ([provenance rules](docs/reference/access.md#origin)); check `cpt release` rules before outward sharing.
- **Check `docs/changes/` for limits and breaking changes.** Line/file caps, signal exit `130`, SHA-256 pinning, and upgrade steps live in [docs/changes/](docs/changes/README.md) and [legacy migration notes](docs/changes/legacy-migration-notes.md).
