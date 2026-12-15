<!-- docs/development-policy.md. Short and concrete; delete sections that do not apply. -->

## Purpose

<!-- What this changes and why. Link the issue or the pull request this replaces. -->

## Changes

<!-- One bullet per change. Paths relative to the repository root. -->

## Decisions

<!-- Anything decided without confirmation, with the reason. -->

## Effect on existing files and data

<!-- What no longer passes, what newly passes, and how to fix existing files. "None" if none. -->

## Verification

<!-- Commands run and their results. Say what was not run and why (CI covers the full workspace). -->

- [ ] `cargo fmt --all`
- [ ] `cargo test` (scope: )
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `python3 docs/formal/check_all.py` (concurrency, time, state transitions, boundaries, permissions)
- [ ] User-visible changes written as a new file in `docs/changes/` (not appended to `README.md`)

## Review notes

<!-- For moves into crates: is the move a separate commit from behaviour changes?
     Core churn (eval/core-churn.py) for outside work, if any. -->
