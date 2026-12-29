"""Commit of concurrent operator grades.

Code: projects/console/src/panels/answer_metrics/checks.rs save_grade
Property: serialized commits require a live grant, a current sample and the observed grade and criteria revision.
Result: stale and ungranted writes are refused. Dropping each check produces a counterexample.
"""
from itertools import product


def check():
    exposed = set()
    for live, current, criteria, prior in product([False, True], repeat=4):
        # Both tabs read an ungraded answer. A competing save, if present,
        # holds the same lock and publishes a different review before this one.
        stored = "first" if prior else None
        guards = dict(grant=live, sample=current, criteria=criteria, review=stored is None)
        final = "second" if all(guards.values()) else stored
        allowed = live and current and criteria and not prior
        assert (final == "second") == allowed
        for omit in guards:
            if not allowed and all(v for k, v in guards.items() if k != omit):
                exposed.add(omit)
    assert exposed == {"grant", "sample", "criteria", "review"}


if __name__ == "__main__":
    check()
