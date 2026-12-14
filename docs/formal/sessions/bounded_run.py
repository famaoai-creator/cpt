"""Running a child program with a deadline: the call ends in bounded time.

Code: src/runtime.rs `run_bounded` and `Ran::truncated` (used by `output_within`,
`output_while`, src/boxed.rs `Prepared::output_within`, src/detect.rs `version`,
src/gate.rs `Gate::answer`, src/agent.rs `hook` and `key_from`, src/channel.rs `Prog::run`,
src/bin/cpt-eval.rs `launch`, the one with an ask), src/platform.rs `end`
Property: however the program behaves (ends at once or never; leaves a program running in
its group, or one that escaped it and holds the pipes for ever; never reads the bytes given
on its stdin), the call returns by the deadline plus the ask plus the grace plus the last
wait (B1). The ask (`Bounds::ask`, zero but for cpt-eval's launches) is the time the
program is given at the deadline to end once its group is asked (TERM): with zero the bound
is what it always was, and `timed_out` keeps its meaning (the deadline stopped it).
Result: holds in every reachable state, with an ask of zero and of ASK (the variant that
keeps the bound without the ask, with one given, fails B1). The copies before (boxed and runtime joined their
readers after killing the group; detect::version read stdout to its end once the program
ended) wait for ever on a program that escaped the group with the pipes. A caller that
writes all of stdin itself before it waits (channel.rs `Prog::run` before) waits for ever on
a program that never reads; `Stdin::Bytes` is written by a thread the call never waits for,
which ends when stopping the tree breaks the pipe.
B2: a truncated output is never read as a decision: a caller decides only from a stdout
that was read whole (no byte dropped over the cap, not held open past the grace by what
the program left running), and refuses otherwise.
Result (B2): holds in every reachable state. Before, the gate read the first 64 KiB of its
program's answer and decided from it, and run_bounded dropped what came over the cap
without a word: a longer answer whose first part is a whole allow was read as an allow.
A stream stopped after the grace and then read as ended is the same hole (the variant that
marks only a stream still open when the call returns).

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

DEADLINE, ASK, GRACE, EXTRA = 3, 2, 2, 1


def model(fixed, end_leftovers, stdin=False, write_first=False, ask=0, bound=None):
    """`stdin`: bytes are given on its stdin. `write_first`: the caller writes them itself
    before it waits (before); otherwise a writer thread of their own does. `ask`: the time
    given at the deadline once the group is asked to end (`platform::end`); a program reaped
    in it has its group stopped at once. `bound`: the B1 bound checked (deadline + ask +
    grace + extra unless given)."""
    bound = DEADLINE + ask + GRACE + EXTRA if bound is None else bound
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
                if ask:
                    return ("C: the deadline: ask the group to end (TERM)", (t, prog, helper, "ask", t, w))
                prog, helper = kill_group(prog, helper)
            else:
                return None
            return waited(t, prog, helper, w)
        if pc == "ask":
            # `end`: reaped in the ask, its group is stopped at once; else killed at its end.
            if prog == "exited" or t - since >= ask:
                prog, helper = kill_group(prog, helper)
                return waited(t, prog, helper, w)
            return None
        return after(st)

    def waited(t, prog, helper, w):
        """The caller's step once the program was reaped (`run_bounded` after its loop)."""
        if not fixed:
            return ("C: join the readers", (t, prog, helper, "join", t, w))
        if end_leftovers:
            prog, helper = kill_group(prog, helper)
        return ("C: wait for the readers, up to the grace", (t, prog, helper, "grace", t, w))

    def after(st):
        """The caller's step while it waits for the readers."""
        t, prog, helper, pc, since, w = st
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
        if not c and t <= bound:
            out.append(("time passes", (t + 1, prog, helper, pc, since, w)))
        return out

    def invariant(st):
        t, _, _, pc, _, _ = st
        return f"the call has not returned at time {t}" if pc != "done" and t > bound else None

    return init, actions, invariant


# B2: what the program writes, in units; the cap keeps fewer than it may write.
WRITES, CAP = 3, 2


def decision_model(flag_over, flag_held):
    """`flag_over`: a stream over the cap is marked cut. `flag_held`: one held open past the
    grace, and then stopped, is marked cut. The fixed caller refuses a marked stream."""
    # state: written, program ("run", "exited"), helper ("none", "holds", "stopped"),
    #        caller ("wait", "grace", "read", "decided", "refused")
    init = (0, "run", "none", "wait")

    def actions(st):
        written, prog, helper, pc = st
        out = []
        if pc in ("decided", "refused"):
            return out
        writing = prog == "run" or helper == "holds"
        if writing and written < WRITES:
            out.append(("P: writes", (written + 1, prog, helper, pc)))
        if prog == "run":
            out.append(("P: ends", (written, "exited", helper, pc)))
            if helper == "none":
                out.append(("P: leaves a helper holding stdout", (written, prog, "holds", pc)))
        if pc == "wait" and prog == "exited":
            out.append(("C: the program ended; wait for the stream", (written, prog, helper, "grace")))
        if pc == "grace":
            if helper == "holds":
                out.append(("C: grace over; stop the helper", (written, prog, "stopped", "read")))
            else:
                out.append(("C: the stream ended", (written, prog, helper, "read")))
        if pc == "read":
            over = written > CAP
            cut = (flag_over and over) or (flag_held and helper == "stopped")
            out.append(("C: refuse a cut answer" if cut else "C: decide from what was kept", (written, prog, helper, "refused" if cut else "decided")))
        return out

    def invariant(st):
        written, _, helper, pc = st
        if pc != "decided":
            return None
        if written > CAP:
            return f"decided from {CAP} of the {written} units it wrote"
        if helper == "stopped":
            return "decided from a stream stopped while its helper could still write"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("B1 a bounded run returns by deadline + ask + grace + the last wait")
    ok &= not report("before: join the readers (expect a counterexample)", check(*model(fixed=False, end_leftovers=False)))
    ok &= report("run_bounded, leftovers given the grace (runtime)", check(*model(fixed=True, end_leftovers=False)))
    ok &= report("run_bounded, leftovers ended at once (boxed)", check(*model(fixed=True, end_leftovers=True)))
    ok &= not report(
        "before: the caller writes all of stdin, then waits (expect a counterexample)",
        check(*model(fixed=True, end_leftovers=False, stdin=True, write_first=True)),
    )
    ok &= report("run_bounded, Stdin::Bytes by a writer never waited for", check(*model(fixed=True, end_leftovers=False, stdin=True)))
    ok &= report("run_bounded, Stdin::Bytes, leftovers ended at once", check(*model(fixed=True, end_leftovers=True, stdin=True)))
    ok &= report("run_bounded with an ask (cpt-eval's launches)", check(*model(fixed=True, end_leftovers=False, ask=ASK)))
    ok &= report("run_bounded with an ask, Stdin::Bytes, leftovers ended at once", check(*model(fixed=True, end_leftovers=True, stdin=True, ask=ASK)))
    ok &= not report(
        "variant: an ask, checked against the bound without it (expect a counterexample)",
        check(*model(fixed=True, end_leftovers=False, ask=ASK, bound=DEADLINE + GRACE + EXTRA)),
    )
    print("B2 a truncated output is never read as a decision")
    ok &= not report("before: neither marked (expect a counterexample)", check(*decision_model(False, False)))
    ok &= not report(
        "before, the gate's first 64 KiB: what came over the cap dropped without a word (expect a counterexample)",
        check(*decision_model(False, True)),
    )
    ok &= not report("variant: a stream stopped after the grace read as ended (expect a counterexample)", check(*decision_model(True, False)))
    ok &= report("run_bounded with Ran::truncated, refused by the caller", check(*decision_model(True, True)))
    sys.exit(0 if ok else 1)
