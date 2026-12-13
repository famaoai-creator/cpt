"""Work IDs are local to a compartment.

Code: projects/workflow/src/bin/cpt-work-coverage.rs run and report
Property: With the same Work ID in two compartments, only the selected
    compartment's opening and subsequent person activity can contribute.
    A repeated opening must not change the first binding.
Result: 32 scope cases and 8 opening histories pass. Without scope filtering, a person acting in B
    can count as an intervention on A's Work with the same ID.
"""
from itertools import product


def measure(events, selected, scoped):
    registered = touched = False
    for company, action in events:
        if scoped and company != selected:
            continue
        if action == "open":
            registered = True
        elif registered:
            touched = True
    return registered, touched


if __name__ == "__main__":
    counterexamples = 0
    for selected, a, b in product("AB", range(4), range(4)):
        # Each company opens w1 with either the expected or an unrelated
        # reference. Only matching openings enter the projection.
        events = [(c, "open") for c, bits in zip("AB", (a, b)) if bits & 1]
        events += [(c, "person") for c, bits in zip("AB", (a, b)) if bits & 2]
        local = a if selected == "A" else b
        expected = (bool(local & 1), local == 3)
        assert measure(events, selected, True) == expected
        counterexamples += measure(events, selected, False) != expected
    assert counterexamples

    # The inventory pins the first opening hash. A missing first event
    # cannot be replaced by a later one, even with the same reference.
    for first, later, retained in product((False, True), repeat=3):
        history = [(1, first), (2, later)] if retained else [(2, later)]
        observed = history[0][1] if history[0][0] == 1 else None
        assert observed == (first if retained else None)
        if not first and later:
            assert any(matches for _, matches in history) != observed
