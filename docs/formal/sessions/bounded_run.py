"""Running a child program with a deadline: the call ends in bounded time.

Code: src/runtime.rs `run_bounded` (used by `output_within`, `output_while`,
src/boxed.rs `Prepared::output_within`, src/detect.rs `version`)
Property: however the program behaves (ends at once or never; leaves a program running in
its group, or one that escaped it and holds the pipes for ever; never reads the bytes given
on its stdin), the call returns by the deadline plus the grace plus the last wait (B1).
Result: holds in every reachable state. The copies before (boxed and runtime joined their
readers after killing the group; detect::version read stdout to its end once the program
ended) wait for ever on a program that escaped the group with the pipes. A caller that
writes all of stdin itself before it waits (channel.rs `Prog::run` before) waits for ever on
a program that never reads; `Stdin::Bytes` is written by a thread the call never waits for,
which ends when stopping the tree breaks the pipe.

Time is in steps of one unit; the caller's steps are urgent (time passes only when the
caller has nothing to do). The program, while it runs, may end, start a helper in its group,
or start one that escaped its group; a helper in the group may end on its own; one that
escaped never does. The pipes are open while the program or a helper runs. With bytes for
its stdin, a writer writes them until the program reads them or no process holds the pipe
(an escaped helper holds it too).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DEADLINE, GRACE, EXTRA = 3, 2, 1
BOUND = DEADLINE + GRACE + EXTRA


def model(fixed, end_leftovers, stdin=False, write_first=False):
    """`stdin`: bytes are given on its stdin. `write_first`: the caller writes them itself
    before it waits (before); otherwise a writer thread of their own does."""
    # state: time, program, helper, caller's pc, when the caller's wait began, the writer
    writer = "writing" if stdin else "none"
    init = (0, "run", "none", "write" if write_first else "poll", 0, writer)

    def pipes_open(prog, helper):
        return prog == "run" or helper in ("group", "escaped")

    def kill_group(prog, helper):
        return ("killed" if prog == "run" else prog), ("gone" if helper == "group" else helper)

    def caller(st):
        """The caller's step, if it has one now."""
        t, prog, helper, pc, since, w = st
        if pc == "write":
            return None if w == "writing" else ("C: written; wait for it", (t, prog, helper, "poll", t, w))
        if pc == "poll":
            if prog == "exited":
                pass
            elif t >= DEADLINE:
                prog, helper = kill_group(prog, helper)
            else:
                return None
            if not fixed:
                return ("C: join the readers", (t, prog, helper, "join", t, w))
            if end_leftovers:
                prog, helper = kill_group(prog, helper)
            return ("C: wait for the readers, up to the grace", (t, prog, helper, "grace", t, w))
        if pc == "join":
            return None if pipes_open(prog, helper) else ("C: readers done; return", (t, prog, helper, "done", t, w))
        if pc == "grace":
            if not pipes_open(prog, helper):
                return ("C: readers done; return", (t, prog, helper, "done", t, w))
            if t - since >= GRACE:
                prog, helper = kill_group(prog, helper)
                return ("C: grace over; kill the group, wait a little more", (t, prog, helper, "extra", t, w))
            return None
        if pc == "extra":
            if not pipes_open(prog, helper) or t - since >= EXTRA:
                return ("C: return what was read (no join)", (t, prog, helper, "done", t, w))
        return None

    def actions(st):
        t, prog, helper, pc, since, w = st
        out = []
        if pc == "done":
            return out
        c = caller(st)
        if c:
            out.append(c)
        if prog == "run":
            out.append(("P: ends", (t, "exited", helper, pc, since, w)))
            if helper == "none":
                out.append(("P: starts a helper in its group", (t, prog, "group", pc, since, w)))
                out.append(("P: starts a helper that escaped its group", (t, prog, "escaped", pc, since, w)))
            if w == "writing":
                out.append(("P: reads its stdin", (t, prog, helper, pc, since, "done")))
        if helper == "group":
            out.append(("H: ends", (t, prog, "gone", pc, since, w)))
        if w == "writing" and not pipes_open(prog, helper):
            out.append(("W: the pipe broke; the writer ends", (t, prog, helper, pc, since, "done")))
        if not c and t <= BOUND:
            out.append(("time passes", (t + 1, prog, helper, pc, since, w)))
        return out

    def invariant(st):
        t, _, _, pc, _, _ = st
        return f"the call has not returned at time {t}" if pc != "done" and t > BOUND else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("B1 a bounded run returns by deadline + grace + the last wait")
    ok &= not report("before: join the readers (expect a counterexample)", check(*model(fixed=False, end_leftovers=False)))
    ok &= report("run_bounded, leftovers given the grace (runtime)", check(*model(fixed=True, end_leftovers=False)))
    ok &= report("run_bounded, leftovers ended at once (boxed)", check(*model(fixed=True, end_leftovers=True)))
    ok &= not report(
        "before: the caller writes all of stdin, then waits (expect a counterexample)",
        check(*model(fixed=True, end_leftovers=False, stdin=True, write_first=True)),
    )
    ok &= report("run_bounded, Stdin::Bytes by a writer never waited for", check(*model(fixed=True, end_leftovers=False, stdin=True)))
    ok &= report("run_bounded, Stdin::Bytes, leftovers ended at once", check(*model(fixed=True, end_leftovers=True, stdin=True)))
    sys.exit(0 if ok else 1)
