"""A work that was sent back, delivered again with its files changed or as they were.

Code: src/work.rs `deliver_checked`, `artifact_gaps`; crates/cpt-work/src/work.rs `fold` (`sent_back`), `as_sent_back`
Property: C (a change) a delivery after a rework that says nothing of it holds at least one artifact that is not as it was sent back; U (the reason is true) one delivered as `unchanged` holds every artifact as it was sent back; G (goes on) from every state a delivery can still be reached
Result: holds in every reachable state, as the run prints them. Mutations give counterexamples: no comparison, as before the fix (C), evidence recorded again taken for a change (C), the files not held against their evidence (U), the reason taken without the comparison (U)

Two artifacts of two contents each. The worker and anyone else who writes the files may act
between any two steps; a delivery reads the files and the log under the work's lock, as one
step. What is compared is bytes: whether a change answers the review is the reviewer's.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402


def model(compare="bytes", gaps=True, reason="checked"):
    # (files, evidence, recorded again since the rework, sent back, status, bad)
    init = ((0, 0), (None, None), False, None, "open", "")

    def actions(s):
        files, ev, again, back, status, bad = s
        if bad:
            return []
        out = []
        for i in (0, 1):
            f = tuple(1 - x if j == i else x for j, x in enumerate(files))
            out.append((f"artifact {i} is written", (f, ev, again, back, status, bad)))
        if status == "open":
            for i in (0, 1):
                e = tuple(files[i] if j == i else x for j, x in enumerate(ev))
                out.append((f"evidence of {i}", (files, e, back is not None, back, status, bad)))
            whole = None not in ev and (ev == files or not gaps)
            if compare == "none":
                same = False
            elif compare == "recorded":
                same = back is not None and not again
            else:
                same = back is not None and ev == back
            if whole and not same:
                wrong = "C: the same files again, with no word of it" if back is not None and files == back else ""
                out.append(("deliver", (files, ev, again, back, "delivered", wrong)))
            if whole and back is not None and (same or reason == "taken"):
                wrong = "U: said to be unchanged, and it is not" if files != back else ""
                out.append(("deliver --unchanged", (files, ev, again, back, "delivered", wrong)))
        if status == "delivered":
            out.append(("rework", (files, ev, False, ev, "open", bad)))
        return out

    return init, actions, lambda s: s[5] or None


def goes_on(init, actions):
    """G: every reachable state has a path to a delivery."""
    states, todo = {init}, [init]
    while todo:
        for _, t in actions(todo.pop()):
            if t not in states:
                states.add(t)
                todo.append(t)
    good = {s for s in states if s[4] == "delivered"}
    grew = True
    while grew:
        more = {s for s in states - good if any(t in good for _, t in actions(s))}
        good |= more
        grew = bool(more)
    print(f"  {'OK  ' if good == states else 'FAIL'} G: a delivery can be reached from {len(good)} of {len(states)} states")
    return good == states


if __name__ == "__main__":
    print("A work sent back, and delivered again")
    ok = report("as written: C, U", check(*model()))
    ok &= goes_on(*model()[:2])
    ok &= not report("before the fix: nothing compared (expect C)", check(*model(compare="none")))
    ok &= not report("evidence recorded again is a change (expect C)", check(*model(compare="recorded")))
    ok &= not report("the files not held against their evidence (expect U)", check(*model(gaps=False)))
    ok &= not report("the reason taken without comparing (expect U)", check(*model(reason="taken")))
    sys.exit(0 if ok else 1)
