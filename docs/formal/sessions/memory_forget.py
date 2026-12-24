"""Session admission and deletion of one memory note in one compartment.

Code: src/life.rs start_with, src/memory.rs forget
Property: No session is admitted between the last idle check and deletion.
  A success entry implies removal, including when removal or audit fails.
Result: 12 reachable states pass. Removing the lock admits a race, and logging success first misreports failed removal.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check, report


def model(lock, intent):
    # A running session stays live through this single deletion attempt.
    def actions(state):
        phase, running, removed, recorded = state
        if not running and (not lock or phase in ("idle", "done")):
            yield "start", (phase, True, removed, recorded)
        if phase == "idle" and not running:
            yield "idle check", ("checked", running, False, False)
        if phase == "checked":
            yield "audit unavailable", ("done", running, False, False)
            yield "audit intent" if intent else "audit success", ("ready", running, False, not intent)
        if phase == "ready":
            for ok in (True, False):
                yield "remove" if ok else "remove failed", ("outcome", running, ok, recorded)
        if phase == "outcome":
            yield "outcome unavailable", ("done", running, removed, recorded)
            yield "record outcome", ("done", running, removed, recorded or removed)

    def invariant(state):
        phase, running, removed, recorded = state
        if phase == "outcome" and removed and running:
            return "removed during session"
        if phase in ("outcome", "done") and recorded and not removed:
            return "false success"

    return check(("idle", False, False, False), actions, invariant)


if __name__ == "__main__":
    for lock, intent, reason in [(False, True, "removed during session"), (True, False, "false success")]:
        _, bad = model(lock, intent)
        assert bad and bad[0] == reason
        print("Legacy counterexample", bad)
    if not report("admission and outcome", model(True, True)):
        sys.exit(1)
