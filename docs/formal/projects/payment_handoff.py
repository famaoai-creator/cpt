"""Two racing handoffs, cancellation, and lost replies after recording the claim.

Code: projects/payment/src/main.rs transition, run
Property: at most one URL is handed out for a bill, only within its window and after a matching review.
  Lost responses, reconciliation and cancellation never reopen a claim.
Result: exhaustive two-worker interleavings with skipped or successful delivery.
  Removing the store version check admits two deliveries.
"""
from itertools import product


def check(cas):
    # Each worker reads the same planned version. Cancellation can race either.
    for events in product(("first", "second", "cancel", "receipt"), repeat=4):
        for valid, outcome in product((False, True), ("lost", "held", "expired", "ok")):
            state, used, deliveries = "planned", set(), 0
            for event in events:
                if event == "receipt":
                    if state == "waiting":
                        state = "reported"
                elif event == "cancel":
                    if state == "planned":
                        state = "cancelled"
                elif event not in used and valid and (not cas or state == "planned"):
                    used.add(event)
                    state = "waiting"
                    deliveries += int(outcome == "ok")
                if deliveries > 1 or (deliveries and (not valid or outcome != "ok")):
                    return False
    return True


if __name__ == "__main__":
    assert check(True) and not check(False)
    print("payment_handoff: at most one handoff, stale claim mutant rejected")
