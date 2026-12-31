"""Loop groups with two competing invocations, a hold and member failure.

Code: src/cli/loops.rs group run, src/loops.rs group_lock and run,
  crates/cpt-services/src/loops.rs Record::finish
Property: only one invocation enters, members are visited in order even
  after failure, held members never start and last success cannot regress.
Result: holds for two invocations and two members, including a backwards
  clock. Removing exclusion, isolation, hold checks or monotonicity fails.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(exclusive=True, isolate=True, holds=True, monotone=True):
    # Each invocation is pending (-1), on member 0/1 or finished (2).
    init = ((-1, -1), (0, 0), (0, 0), False)

    def actions(state):
        positions, visits, last, bad = state
        for i, pos in enumerate(positions):
            def step(next_pos, count, history, violation):
                return (positions[:i] + (next_pos,) + positions[i+1:],
                        visits[:i] + (count,) + visits[i+1:], history, violation)

            if pos == -1:
                if not exclusive or positions[1-i] not in (0, 1):
                    yield f"enter {i}", step(0, 0, last, False)
            elif pos < 2:
                for outcome in ("held", "failure", "success"):
                    for now in (1, 2):
                        updated = list(last)
                        started = outcome != "held" or not holds
                        if started and outcome == "success":
                            updated[pos] = max(last[pos], now) if monotone else now
                        end = 2 if outcome == "failure" and not isolate else pos + 1
                        violation = (started and outcome == "held") or updated[pos] < last[pos]
                        yield f"{i} member {pos} {outcome}", step(end, visits[i]+1, tuple(updated), violation)

    def invariant(state):
        positions, visits, _, bad = state
        if all(pos in (0, 1) for pos in positions):
            return "two invocations entered"
        if any(count != max(pos, 0) for pos, count in zip(positions, visits)):
            return "member skipped after failure"
        if bad:
            return "held program started or success moved back"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = report("loop group", check(*model()))
    for guard in ("exclusive", "isolate", "holds", "monotone"):
        ok &= not report("known-bad: omit " + guard, check(*model(**{guard: False})))
    sys.exit(0 if ok else 1)
