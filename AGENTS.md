# AGENTS.md — Repository Rules for AI Coding Agents

Single shared rule file for AI coding agents working on the `cpt` repository (Antigravity, Codex, Cursor, Devin). Read [docs/development-policy.md](docs/development-policy.md) before making changes.

## Core Design Rules

- **Keep tool-specific code outside core (`src/`).** Route tool-specific implementations through extension points (adapters, WASM, seam, worker contracts). See [docs/extending.md](docs/extending.md) and [docs/core-model.md](docs/core-model.md).
- **Keep decisions delegatable.** Human decisions should be delegatable via `autonomy.toml` rules. Do not introduce new human-only operations unless strictly required to prevent self-approval or protect OS/external trust boundaries; enforce mandatory limits with control packs or Cedar `forbid`.
- **Cross the core boundary only via stable contracts.** Programs outside core (`projects/`, `kits/`, `adapters/`, external clients) may only call commands, flags, `cpt_client`, MCP tools, ABIs, and versioned JSON schemas listed in [docs/core-surface.md](docs/core-surface.md).
- **One implementation for shared and security-critical logic.** Reuse existing helpers (`cpt::name` / `cpt_client::name` for identifier validation, `cpt_client::files::read_*_at_most` for bounded reads, `platform::locked` for file locks, `tests/support/` for test helpers).
- **Hard invariants:**
  - Bound all external inputs and validate once at entry into typed values.
  - Never print or log secrets.
  - Never write `unsafe`.
  - No control characters in identifiers or user-facing strings.

## Documentation & Change Notes

- Document user-visible or breaking changes in a **new file under [docs/changes/](docs/changes/README.md)** in the same pull request (include prior behavior, new behavior, and migration steps). Never append release notes to the root [README.md](README.md).
- Do not break markers or strings asserted by tests:
  - `<!-- core-surface:begin -->` / `<!-- core-surface-flags:begin -->` in [docs/core-surface.md](docs/core-surface.md) (`tests/boundaries.rs`).
  - Exact inventory markers and strings in [docs/extending.md](docs/extending.md) (`tests/ext_alignment.rs`, `tests/wasm_adapter.rs`).
- Treat concept/plan drafts listed under "Non-Normative" in [docs/README.md](docs/README.md) as background only — not as current CLI or schema specs.

## Workflow & Verification

- State assumptions before editing; confirm ambiguities; keep changes strictly scoped to the request.
- Add or update tests for every behavior change.
- Run and report exact results before finishing (also note anything that could not be run):
  - `cargo fmt --all -- --check`
  - `cargo clippy --all-targets -- -D warnings` (or affected workspace crates)
  - Relevant `cargo test` targets (always include `tests/boundaries.rs` and `tests/schemas.rs` when touching core surface, file I/O, or schemas)
  - `python3 docs/formal/check_all.py` for changes affecting concurrency, time, state transitions, boundaries, or permissions.
