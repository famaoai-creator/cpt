# CI reports known vulnerabilities of the locked dependencies

A new CI job, `Dependency advisories`, runs `cargo audit` on `Cargo.lock` against the
RustSec advisory database. It fails when a locked dependency has a vulnerability that an
update fixes, and only lists one with no fixed version yet (`eval/dependency-advisories.py`
decides; a report that cannot be read fails).

The job is not among the required checks in `.github/rulesets`: the database changes
without the repository changing, so a new advisory would otherwise block unrelated pull
requests. To act on a failure, update the dependency (`cargo update -p <crate>`), or
replace it.

`projects/browser` no longer uses `unsafe` to hand the DevTools pipes to the browser. The
only `unsafe` left outside tests is in the WASM guest macros of `crates/cpt-adapter`,
which [the development policy](../development-policy.md) now names as the exception.
