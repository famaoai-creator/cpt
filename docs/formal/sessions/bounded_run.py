"""Running a child program with a deadline: the call ends in bounded time.

Code: src/runtime.rs `run_bounded`, `Ran::truncated`, `Bounds::keep_on_interrupt` and
`Ran::interrupted` (used by `output_within`,
`output_while`, src/boxed.rs `Prepared::output_within`, src/detect.rs `version`,
src/gate.rs `Gate::answer`, src/agent.rs `hook` and `key_from`, src/channel.rs `Prog::run`,
src/bin/cpt-eval.rs `launch`, the one with an ask), src/platform.rs `end`, src/interrupt.rs `by`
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
B3: once cpt is interrupted (src/interrupt.rs `by`), the call returns within a tick, the
ask, the grace and the last wait of the signal, and the program's group is empty when it
returns, however the signal falls (before the program starts, between the check and the
start, while it runs, while the readers are waited for).
With `Bounds::keep_on_interrupt` (cpt-eval's launches), the call returns what the program
wrote until it was ended, marked interrupted, within the same bound: its output is waited
for as after any end, within the grace and the last wait.
Result (B3): holds in every reachable state, with and without keeping the output. Looked at
only before the program starts (the variant), a signal just after the check is seen at the
deadline only. Keeping the output by joining the readers (the variant) waits for ever on a
program that escaped its group with the pipes.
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
    given at the deadline once the group is asked to end (`platform::end`), to the whole group:
    a program reaped in it leaves its helper the rest of it. `bound`: the B1 bound checked (deadline + ask +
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
            # `end`: the whole group has the ask (its head may be reaped first); what is left
            # of it is killed at its end.
            if (prog == "exited" and helper != "group") or t - since >= ask:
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


# B3: a deadline far enough that only the signal can end the wait sooner.
LONG = 8


def interrupted(loop_check, ask=0, keep=None):
    """B3. A signal may come at any time (cpt-eval, or the cpt a loop runs, interrupted):
    `run_bounded` looks at the interrupt before it starts the program and, with `loop_check`,
    in its wait; once it is set the program is ended as at its deadline (asked first and
    given `ask`) and the call returns at once. The check and the start are two steps, so a
    signal may come between them. Without `loop_check` (the variant) it is looked at only
    before the start. `keep`: once the program is ended, its output is returned: "grace"
    (the code) waited for within the grace and the last wait, "join" (the variant) by
    joining the readers. A call that returns with the output kept ends in "kept"."""
    bound = 1 + ask + GRACE + EXTRA
    # state: time, program, helper, caller's pc, when the caller's step began, the signal
    init = (0, "unborn", "none", "check", 0, None)

    def pipes_open(prog, helper):
        return prog == "run" or helper in ("group", "escaped")

    def kill_group(prog, helper):
        return ("killed" if prog == "run" else prog), ("gone" if helper == "group" else helper)

    def caller(st):
        t, prog, helper, pc, since, sig = st
        if pc == "check":
            if sig is not None:
                return ("C: interrupted: nothing is started", (t, prog, helper, "done", t, sig))
            return ("C: not interrupted", (t, prog, helper, "spawn", t, sig))
        if pc == "spawn":
            return ("C: start the program", (t, "run", helper, "poll", t, sig))
        if pc == "poll":
            if loop_check and sig is not None:
                if ask:
                    return ("C: interrupted: ask the group to end (TERM)", (t, prog, helper, "iask", t, sig))
                prog, helper = kill_group(prog, helper)
                if keep:
                    return ("C: interrupted: kill the group; wait for its output", (t, prog, helper, keep, t, sig))
                return ("C: interrupted: kill the group, return", (t, prog, helper, "done", t, sig))
            if prog == "exited":
                return ("C: it ended; wait for the readers", (t, prog, helper, "grace", t, sig))
            if t >= LONG:
                prog, helper = kill_group(prog, helper)
                return ("C: the deadline: kill the group", (t, prog, helper, "grace", t, sig))
            return None
        if pc == "iask":
            if (prog == "exited" and helper != "group") or t - since >= ask:
                prog, helper = kill_group(prog, helper)
                if keep:
                    return ("C: ended (what is left of the group killed at the ask's end); wait for its output", (t, prog, helper, keep, t, sig))
                return ("C: ended (what is left of the group killed at the ask's end); return", (t, prog, helper, "done", t, sig))
            return None
        if pc == "join":
            return None if pipes_open(prog, helper) else ("C: readers joined; return the output kept", (t, prog, helper, "kept", t, sig))
        # After an interrupt with `keep`, the end is the same, and the output read is returned.
        end = "kept" if keep and sig is not None and prog != "unborn" else "done"
        if pc == "grace":
            if not pipes_open(prog, helper):
                return ("C: readers done; return", (t, prog, helper, end, t, sig))
            if t - since >= GRACE:
                prog, helper = kill_group(prog, helper)
                return ("C: grace over; kill the group, wait a little more", (t, prog, helper, "extra", t, sig))
            return None
        if pc == "extra":
            if not pipes_open(prog, helper) or t - since >= EXTRA:
                return ("C: return what was read", (t, prog, helper, end, t, sig))
        return None

    def actions(st):
        t, prog, helper, pc, since, sig = st
        out = []
        if pc in ("done", "kept"):
            return out
        if sig is None:
            out.append(("S: a signal", (t, prog, helper, pc, since, t)))
        c = caller(st)
        if c:
            out.append(c)
        if prog == "run":
            out.append(("P: ends", (t, "exited", helper, pc, since, sig)))
            if helper == "none":
                out.append(("P: starts a helper in its group", (t, prog, "group", pc, since, sig)))
                out.append(("P: starts a helper that escaped its group", (t, prog, "escaped", pc, since, sig)))
        if helper == "group":
            out.append(("H: ends", (t, prog, "gone", pc, since, sig)))
        if not c and t <= LONG + bound:
            out.append(("time passes", (t + 1, prog, helper, pc, since, sig)))
        return out

    def invariant(st):
        t, prog, helper, pc, _, sig = st
        returned = pc in ("done", "kept")
        if sig is not None and not returned and t > sig + bound:
            return f"B3: the call has not returned at time {t}, the signal came at {sig}"
        if returned and (prog == "run" or helper == "group"):
            return "B3: the call returned with its group still running"
        if keep and pc == "done" and sig is not None and prog != "unborn":
            return "B3: the output of a program ended by the signal was not returned"
        return None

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
    print("B3 within the ask, the grace and the last wait of a signal the call returns, its group empty")
    ok &= not report(
        "variant: the interrupt looked at only before the start (expect B3)",
        check(*interrupted(loop_check=False)),
    )
    ok &= report("run_bounded: looked at before the start and in the wait", check(*interrupted(loop_check=True)))
    ok &= report("run_bounded with an ask", check(*interrupted(loop_check=True, ask=ASK)))
    ok &= not report(
        "variant: the output kept by joining the readers (expect B3)",
        check(*interrupted(loop_check=True, ask=ASK, keep="join")),
    )
    ok &= report("run_bounded with an ask, keeping the output (cpt-eval's launches)", check(*interrupted(loop_check=True, ask=ASK, keep="grace")))
    print("B2 a truncated output is never read as a decision")
    ok &= not report("before: neither marked (expect a counterexample)", check(*decision_model(False, False)))
    ok &= not report(
        "before, the gate's first 64 KiB: what came over the cap dropped without a word (expect a counterexample)",
        check(*decision_model(False, True)),
    )
    ok &= not report("variant: a stream stopped after the grace read as ended (expect a counterexample)", check(*decision_model(True, False)))
    ok &= report("run_bounded with Ran::truncated, refused by the caller", check(*decision_model(True, True)))
    sys.exit(0 if ok else 1)
