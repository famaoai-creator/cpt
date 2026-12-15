---
name: rust-implementer
description: What is particular to changing cpt (a Rust workspace) in the software factory, on top of the kit's implementer skill - which test target to run while iterating, and what the checks expect. Use when a work asks you to fix an issue in the cpt repository.
---

# Changing cpt

The kit's `implementer` skill says how to work in the matter's checkout (no shell, `dev:test`
and `dev:checks`, the change report). This is cpt's own part. It is named by cpt's project
definition (`docs/self-improvement/cpt.json`), and so is the document you must follow:
`docs/development-policy.md` (read it in your tree first).

## Tests

- The full run is `cargo test` over the whole workspace. It is slow: while you are iterating,
  call `dev:test` with `target` = one test file's name without `.rs` (`matter` for
  `tests/matter.rs`), and `filter` = part of a test's name if you want one test.
- Tests in `tests/` show how behavior is verified; follow them exactly. Helpers are in
  `tests/support/tree.rs`: add to them, do not copy them.
- One behavior changed, one test added, named as a sentence; check what is allowed and what
  is refused.

## Checks

- `cargo fmt --all --check` comes first: you cannot run the formatter, so lay your lines out
  as `rustfmt.toml` would; when the check fails, its report shows the layout it wants.
- `cargo clippy --all-targets` with warnings as errors: keep the style of neighboring code.
- The formal models (`docs/formal/check_all.py`): a change to concurrency, time, state
  transitions, boundaries or permissions changes or adds a model.
- The boundary tests (`tests/boundaries.rs`) are part of the test run: nothing tool-specific
  in `src/`; code outside the core reaches cpt through its commands and `cpt_client`.

## Rules

- Do not edit the crate's public contract (schemas, CLI output shapes) unless the issue asks
  for it.
- A user-visible change is written, in Japanese and in the same change, as one new file in
  `docs/changes/` named for its topic (no number; see `docs/changes/README.md`). Do not
  append paragraphs to the sections of the root `README.md`: matters running at the same
  time all write at the ends of those sections, and the conflicts use up rework rounds.
