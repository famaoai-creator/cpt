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

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test` (scope: )
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `python3 docs/formal/check_all.py --require-all` (model, invariant, run/failed/skipped)
- [ ] User-visible changes written as a new file in `docs/changes/` (not appended to `README.md`)

<!-- See docs/development-checks.md. Report selected consumer tests, OS and real vs simulated coverage.
     On updates, include retests after conflicts and identify the commit for any CI results cited. -->

## Review notes

<!-- Only relevant findings and evidence:
     Functionality and delegation: allowed/refused cases, scope of future decisions.
     Non-functional requirements: isolation, partial failures, recovery, concurrent writes, scale.
     UX and operations: current state, reason, stopping, diagnostics and retry. -->

<!-- For moves into crates: is the move a separate commit from behaviour changes?
     Core churn (eval/core-churn.py) for outside work, if any. -->
