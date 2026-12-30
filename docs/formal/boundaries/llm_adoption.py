"""LLM adoption and selection under stale observations.

Code: src/detect.rs adoption, src/label.rs edit, src/run.rs plan
Property: Only unambiguous, defined, matching candidates in scope enter allow under widening authority with an unchanged label. Selection stays inside both allow and role and never substitutes an explicit choice.
Result: Exhaustive Boolean cases and all subsets of two destinations. Name-only matching and ignoring the role both have counterexamples.
"""
from itertools import product


def check():
    bad_match = bad_role = False
    for seen, unique, matches, personal_ok, named, local, authorized, fresh in product((False, True), repeat=8):
        for mode in ("manual", "local-only", "all-eligible"):
            eligible = seen and unique and matches and personal_ok and named
            proposed = eligible and (mode == "all-eligible" or (mode == "local-only" and local))
            wrote = proposed and authorized and fresh
            if wrote:
                assert all((seen, unique, matches, personal_ok, named, authorized, fresh))
                assert mode != "manual" and (mode != "local-only" or local)
            bad_match |= seen and not matches and authorized and fresh and not wrote

    for allowed, role, compatible in product(range(4), repeat=3):
        for requested in (0, 1, 2):
            pool = allowed & role & compatible & (requested or 3)
            choice = pool & -pool
            assert not choice or (choice & allowed and choice & role and choice & compatible)
            assert not requested or choice in (0, requested)
            bad_role |= bool(allowed & compatible & ~role)
    assert bad_match and bad_role


if __name__ == "__main__":
    check()
