"""Two trees, one local subject. Interleave two workers and a change before commit."""
from itertools import product


def check():
    # Each guard can change independently after the first worker claimed the row.
    guards = ("tree", "version", "open", "policy", "role", "registration", "hold_clear")
    mutants = (*guards, "empty", "retry_started", "consume_preflight", "double_claim")
    caught = set()
    cases = 0
    for flags in product((False, True), repeat=len(guards)):
        current = dict(zip(guards, flags))
        for result in ("preflight", "shadow", "empty", "escalate", "answer"):
            cases += 1
            expected = (all(flags) and result == "answer", result == "preflight", False)
            for mutation in (None, *mutants):
                # Both callers read the same open snapshot. Only the first takes the lock first.
                claimed = result != "preflight" or mutation == "consume_preflight"
                second_claims_while_busy = claimed and mutation == "double_claim"
                if mutation == "retry_started" and result == "escalate":
                    claimed = False
                body = result == "answer" or (mutation == "empty" and result == "empty")
                writes = body and all(ok for name, ok in current.items() if mutation != name)
                actual = (writes, not claimed, second_claims_while_busy)
                if mutation is None:
                    assert actual == expected
                elif actual != expected:
                    caught.add(mutation)
    assert caught == set(mutants)
    print(cases, "cases,", len(caught), "mutants caught")


if __name__ == "__main__":
    check()
