"""Running a child program with a deadline: the call ends in bounded time.

Code: src/runtime.rs `run_bounded` (used by `output_within`, `output_while`,
src/boxed.rs `Prepared::output_within`, src/detect.rs `version`)
Property: however the program behaves (ends at once or never; leaves a program running in
its group, or one that escaped it and holds the pipes for ever), the call returns by the
deadline plus the grace plus the last wait (B1).
Result: holds in every reachable state. The copies before (boxed and runtime joined their
readers after killing the group; detect::version read stdout to its end once the program
ended) wait for ever on a program that escaped the group with the pipes.

Time is in steps of one unit; the caller's steps are urgent (time passes only when the
caller has nothing to do). The program, while it runs, may end, start a helper in its group,
or start one that escaped its group; a helper in the group may end on its own; one that
escaped never does. The pipes are open while the program or a helper runs.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DEADLINE, GRACE, EXTRA = 3, 2, 1
BOUND = DEADLINE + GRACE + EXTRA


def model(fixed, end_leftovers):
    # state: time, program, helper, caller's pc, when the caller's wait began
    init = (0, "run", "none", "poll", 0)

    def pipes_open(prog, helper):
        return prog == "run" or helper in ("group", "escaped")

    def kill_group(prog, helper):
        return ("killed" if prog == "run" else prog), ("gone" if helper == "group" else helper)

    def caller(st):
        """The caller's step, if it has one now."""
        t, prog, helper, pc, since = st
        if pc == "poll":
            if prog == "exited":
                pass
            elif t >= DEADLINE:
                prog, helper = kill_group(prog, helper)
            else:
                return None
            if not fixed:
                return ("C: join the readers", (t, prog, helper, "join", t))
            if end_leftovers:
                prog, helper = kill_group(prog, helper)
            return ("C: wait for the readers, up to the grace", (t, prog, helper, "grace", t))
        if pc == "join":
            return None if pipes_open(prog, helper) else ("C: readers done; return", (t, prog, helper, "done", t))
        if pc == "grace":
            if not pipes_open(prog, helper):
                return ("C: readers done; return", (t, prog, helper, "done", t))
            if t - since >= GRACE:
                prog, helper = kill_group(prog, helper)
                return ("C: grace over; kill the group, wait a little more", (t, prog, helper, "extra", t))
            return None
        if pc == "extra":
            if not pipes_open(prog, helper) or t - since >= EXTRA:
                return ("C: return what was read (no join)", (t, prog, helper, "done", t))
        return None

    def actions(st):
        t, prog, helper, pc, since = st
        out = []
        if pc == "done":
            return out
        c = caller(st)
        if c:
            out.append(c)
        if prog == "run":
            out.append(("P: ends", (t, "exited", helper, pc, since)))
            if helper == "none":
                out.append(("P: starts a helper in its group", (t, prog, "group", pc, since)))
                out.append(("P: starts a helper that escaped its group", (t, prog, "escaped", pc, since)))
        if helper == "group":
            out.append(("H: ends", (t, prog, "gone", pc, since)))
        if not c and t <= BOUND:
            out.append(("time passes", (t + 1, prog, helper, pc, since)))
        return out

    def invariant(st):
        t, _, _, pc, _ = st
        return f"the call has not returned at time {t}" if pc != "done" and t > BOUND else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("B1 a bounded run returns by deadline + grace + the last wait")
    ok &= not report("before: join the readers (expect a counterexample)", check(*model(fixed=False, end_leftovers=False)))
    ok &= report("run_bounded, leftovers given the grace (runtime)", check(*model(fixed=True, end_leftovers=False)))
    ok &= report("run_bounded, leftovers ended at once (boxed)", check(*model(fixed=True, end_leftovers=True)))
    sys.exit(0 if ok else 1)
