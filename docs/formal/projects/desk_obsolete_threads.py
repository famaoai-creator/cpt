"""Retiring old improvement threads under competing ticks.

Code: projects/desk/src/main.rs retire_obsolete, close_statements and run_turn
Property: two ticks observing a queued obsolete thread may race with a worker claim. The worker and cleanup cannot both win, at most one closure is recorded and a completed judgment survives.
Result: holds for all interleavings. Removing the transaction status check allows a double closure or a closure after a successful claim.
"""

from itertools import permutations


def check(recheck):
    for order in permutations(("read1", "close1", "read2", "close2", "claim")):
        if any(order.index("read" + i) > order.index("close" + i) for i in "12"):
            continue
        for initial in (None, "kept", "worse", "expired"):
            state, judgment = "queued", initial
            seen = set()
            claimed = closed = 0
            for action in order:
                if action == "claim":
                    if state == "queued":
                        state, claimed = "running", 1
                elif action.startswith("read"):
                    if state == "queued":
                        seen.add(action[-1])
                elif action[-1] in seen and (not recheck or state == "queued"):
                    state, judgment = "closed", judgment or "obsolete"
                    closed += 1
            if claimed + closed != 1 or judgment != (initial or ("obsolete" if closed else None)):
                return order
    return None


if __name__ == "__main__":
    assert check(True) is None
    assert check(False) is not None
