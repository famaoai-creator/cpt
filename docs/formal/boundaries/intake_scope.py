"""A scoped intake round starts work only at the selected source.

Code: src/cli/intake.rs poll_once and autonomy_round, src/classify.rs
    release_held_for and run_for, src/scout.rs run_for
Property: A scoped poll cannot start another source's work or a global tick.
    An unscoped poll retains all stages. A no-run poll still releases passed items.
Result: 12 combinations pass. Previously selecting A also released B's held
    items even with no-run, and a normal scoped poll started the global tick.
    Destination policy is separate. Selection applies to origins only.
"""
from itertools import product


def round_actions(selected, no_run, old):
    for origin in ("A", "B"):
        local = selected in (None, origin)
        if local:
            yield origin, "poll"
            if not no_run:
                yield origin, "handoff"
        if old or local:
            yield origin, "release"
            if not no_run:
                yield origin, "classify"
                yield origin, "scout"
    if not no_run and (old or selected is None):
        yield "*", "tick"


if __name__ == "__main__":
    for selected, no_run, old in product((None, "A", "B"), (False, True), (False, True)):
        actual = set(round_actions(selected, no_run, old))
        stages = ("poll", "release") if no_run else ("poll", "release", "scout", "classify", "handoff")
        expected = set(product([selected] if selected else ["A", "B"], stages))
        if not selected and not no_run:
            expected.add(("*", "tick"))
        assert (actual != expected) == (old and selected is not None)
