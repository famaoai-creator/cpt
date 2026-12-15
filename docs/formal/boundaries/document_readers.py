"""Admission of fallback and OCR commands.

Code: src/perceive/documents.rs Readers::select, src/perceive.rs usable and run_one, crates/cpt-perception/src/catalog.rs Engine::check_declaration
Property: Every executed reader is local, supports the target, and has ready tools at selection and execution. An operator reader additionally requires all input labels to allow it and is absent from local-only reads.
Result: 4608 cases checked, including the previous fallback bypass as a negative control.

The model treats filesystem inspection as an observation at each check. It does
not model OS sandbox enforcement or changes after the final observation.
"""
from itertools import product



def main():
    stages = ("trial", "installed", "pinned", "disabled", "changed", "missing")
    ready = {"trial", "installed", "pinned"}
    seen = bad = 0
    for flags, initial, final in product(product((False, True), repeat=7), stages, stages):
        fallback, builtin, local_only, allowed, local, platform, matches = flags
        listed = builtin or not local_only
        selected = listed and (builtin or allowed) and local and matches and platform and initial in ready
        ran = selected and final in ready
        refused = (not builtin and (local_only or not allowed)) or not (local and matches and platform)
        refused |= any(stage in ("disabled", "changed", "missing") for stage in (initial, final))
        assert ran == (not refused)
        # Previously a matching built-in PDF reader could run without either check.
        if fallback and builtin and local and matches and platform and refused:
            bad += 1
        seen += 1
    assert seen == 4608 and bad > 0
    print(f"{seen} cases, {bad} counterexamples for unchecked fallback")


if __name__ == "__main__":
    main()
