"""Two callers revoke one existing Console grant.

Code: src/console.rs revoke
Property: At most one caller reaches the audit append, even if overlapping file removals could both report success.
Result: Serializing removal suffices. Releasing before removal admits two writers.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check


def explore(serialize):
    def steps(state):
        present, callers = state
        for i, phase in enumerate(callers):
            def advance(new, exists=present):
                return (i, new), (exists, callers[:i] + (new,) + callers[i + 1:])

            if phase == "ready" and not (serialize and "removing" in callers):
                yield advance("removing" if present else "absent")
            if phase == "removing":
                yield advance("audit", False)
            if phase == "audit":
                yield advance("done")
                yield advance("audit failed")

    def invariant(state):
        present, callers = state
        writers = sum(c in ("audit", "done", "audit failed") for c in callers)
        if writers > 1 or (writers and present):
            return "duplicate audit attempt or grant still present"
        if callers == ("absent", "absent"):
            return "both missed the existing grant"

    return check((True, ("ready", "ready")), steps, invariant)


if __name__ == "__main__":
    count, problem = explore(True)
    assert problem is None, problem
    assert explore(False)[1] is not None
    print(f"console_revoke: checked {count} states")
