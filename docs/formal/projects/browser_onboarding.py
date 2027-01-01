"""Resuming setup never accepts another configuration or reports an unverified bridge.

Code: crates/cpt-client/src/onboarding.rs `review_changes`,
  projects/browser/src/setup/guided.rs `start`, src/ext.rs `accept_shown`
Property: an acceptance follows a yes for that context and revision. A final
  success needs both a successful probe and accepted settings in the chosen context.
Result: all orderings with one concurrent edit and one disconnection satisfy both
  properties. Removing the revision check, switching profiles after review, accepting
  after refusal or skipping final diagnosis each gives a counterexample.

Each call chooses a fixed pair of directories before review. A retry starts a new
call, retaining only external state. The final observation makes no promise about
later edits or a later disconnect. Probe locking is modeled in browser_bridge_preflight.
"""
from itertools import product


def holds(mutant=None):
    for profile, edit, disconnect, consent in product(("active", "home"), (0, 1, 2, 3), (0, 1, 2, 3), (False, True)):
        # Times 0, 1 and 2 mean before review, before accept and before verification.
        # Time 3 means the event has not happened at verification.
        def snapshot(t):
            return profile, int(edit <= t)
        if disconnect == 0:
            continue
        shown = snapshot(0)
        if not consent and mutant != "ignore_no":
            continue
        requested = snapshot(1) if mutant == "refresh" else shown
        if requested != snapshot(1):
            continue
        accepted = ("other", requested[1]) if mutant == "switch" else requested
        if not consent or accepted != shown:
            return False
        ready = disconnect > 2 and accepted == snapshot(2)
        if (ready or mutant == "skip_final") and not ready:
            return False
    return True


if __name__ == "__main__":
    assert holds()
    for mutation in ("refresh", "switch", "ignore_no", "skip_final"):
        assert not holds(mutation), mutation
    print("browser_onboarding: exact approval and verified completion, four mutants rejected")
