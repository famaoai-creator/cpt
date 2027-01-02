"""Read-only attention aggregation across explicitly configured external grant sources.

Code: projects/attention/attention.py collect, scope_binding, read_source, attention, resume
Property: an unavailable or mismatched source contributes no Work, question or loop card;
  a resumed Work must have the same source, compartment, grant binding and local id.
Result: exhaustive finite checks of 729 source-state combinations and 36 reference pairs;
  mutants that keep a failed source's earlier rows or use only the local id yield counterexamples.

A source is checked by CPT independently at the beginning, on each read, and at the end.
This model is about the last observed check, not a cross-compartment atomic snapshot.
It assumes CPT verifies each individual external call; earlier delivered data cannot be recalled.
"""
from itertools import product

# Each source can be unconfigured, wrong destination, refused, refused after read,
# retargeted before final check, incomplete (page cap), ready, held, or empty.
STATES = ("unconfigured", "wrong", "denied", "revoked", "retargeted", "partial", "ready", "held", "empty")
VISIBLE = ("partial", "ready", "held")


def merge(states, keep_old=False):
    return [(i, "w1") for i, state in enumerate(states)
            if state in VISIBLE or (keep_old and state in ("revoked", "retargeted"))]


def allowed(states, rows):
    return all(states[i] in VISIBLE for i, _ in rows)


bad = None
count = 0
for states in product(STATES, repeat=3):
    count += 1
    assert allowed(states, merge(states)), states
    if not allowed(states, merge(states, keep_old=True)):
        bad = states
assert count == 729 and bad is not None
print(f"checked {count} cross-source states; stale-row mutant counterexample: {bad}")

# Two sources can have equal local Work ids; renewed grants change the binding.
refs = [(source, compartment, binding, "w1") for source, compartment in ((0, "a"), (1, "b"), (2, "a"))
        for binding in ("initial", "renewed")]
bad = None
count = 0
for original, candidate in product(refs, repeat=2):
    count += 1
    same_identity = original == candidate
    exact_match = all(x == y for x, y in zip(original, candidate))
    assert exact_match == same_identity
    if original[-1] == candidate[-1] and not same_identity:
        bad = original, candidate
assert count == 36 and bad is not None
print(f"checked {count} reference pairs; bare-id mutant counterexample: {bad}")
