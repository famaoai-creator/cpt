"""A program run by a program built on cpt: the run ends in bounded time and is never cut short.

Code: crates/cpt-client/src/run.rs `run_bounded` (used by `Cpt::call_within` and
`Cpt::send_within`, projects/console/src/extension.rs `run_pinned`,
projects/companion/src/server/media.rs `run_bounded_command`,
projects/workflow/src/checker.rs `execute`, projects/operator/src/main.rs `call`)
Property: R1: with a limit, the call returns by the limit plus one step, however the
program behaves (ends at once or never; leaves a helper in its group, or one that escaped
the group and holds the pipes for ever; writes more than the cap). R2: the call gives a
result only when the program ended and its output was read whole within the cap: what it
gives is never a cut output read as an answer. R3: with a group of its own, when the call
returns without a result, nothing of the program's group runs.
Result: holds in every reachable state, with and without a group of its own. The variant
that joins the readers before it returns (as the copies in the console and the companion
did after a kill) waits for ever on a helper that holds the pipes: R1 fails. The variant
that returns what was read up to the cap fails R2.

Time is in steps of one unit; the caller's steps are urgent. The program, while it runs,
may end, start a helper in its group, or start one that escaped its group; a helper in the
group may end on its own; one that escaped never does. The output is at its end when no
process holds the pipe. The program may write past the cap at any time while it runs.
Not modelled: the bytes for stdin (a writer of their own, never waited for) and the
diagnostics (read as the output is, kept up to their own cap, never an error).
Without a group of its own, a helper outlives the call (R3 is claimed for a group only):
the console and the companion keep the terminal's Ctrl-C for their programs instead.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LIMIT = 3


def model(own_group, join_readers=False, keep_cut=False):
    # state: time, program, helper, output ("open", "over" the cap), caller, result
    init = (0, "run", "none", "open", "wait", None)

    def pipes_open(prog, helper):
        return prog == "run" or helper in ("group", "escaped")

    def stop(prog, helper):
        """`stop`: the group when it has its own, else the program only."""
        helper = "gone" if (own_group and helper == "group") else helper
        return ("ended" if prog == "run" else prog), helper

    def caller(st):
        t, prog, helper, out, pc, res = st
        if pc == "wait":
            if out == "over":
                if keep_cut:
                    return ("C: over the cap; give what was read", (t, prog, helper, out, "done", "ran"))
                prog, helper = stop(prog, helper)
                return ("C: over the cap; stop it", (t, prog, helper, out, "stopped", None))
            if not pipes_open(prog, helper) and prog == "ended":
                return ("C: output at its end, program ended; give it", (t, prog, helper, out, "done", "ran"))
            if t >= LIMIT:
                prog, helper = stop(prog, helper)
                return ("C: the limit; stop it", (t, prog, helper, out, "stopped", None))
            return None
        if pc == "stopped":
            if join_readers and pipes_open(prog, helper):
                return None
            return ("C: return the error", (t, prog, helper, out, "done", "stopped"))
        return None

    def actions(st):
        t, prog, helper, out, pc, res = st
        if pc == "done":
            return []
        step = caller(st)
        if step:
            return [step]
        acts = []
        if prog == "run":
            acts.append(("P: ends", (t, "ended", helper, out, pc, res)))
            if out == "open":
                acts.append(("P: writes past the cap", (t, prog, helper, "over", pc, res)))
            if helper == "none":
                acts.append(("P: starts a helper in its group", (t, prog, "group", out, pc, res)))
                acts.append(("P: starts a helper that leaves the group", (t, prog, "escaped", out, pc, res)))
        if helper == "group":
            acts.append(("H: ends", (t, prog, "gone", out, pc, res)))
        if t < LIMIT + 3:
            acts.append(("time passes", (t + 1, prog, helper, out, pc, res)))
        return acts

    def invariant(st):
        t, prog, helper, out, pc, res = st
        if pc != "done" and t > LIMIT + 1:
            return "R1: the call has not returned a step after its limit"
        if res == "ran" and (out == "over" or prog != "ended" or pipes_open(prog, helper)):
            return "R2: a result from a program that did not end, or from an output that was cut or still open"
        if own_group and res == "stopped" and (prog == "run" or helper == "group"):
            return "R3: the call returned an error and the program's group still runs"
        return None

    return init, actions, invariant


def main():
    ok = True
    for own_group in (True, False):
        ok &= report(f"run_bounded (own group: {own_group})", check(*model(own_group)))
    print("  variants (each must fail):")
    for name, kw in [("joins the readers before returning", {"join_readers": True}), ("gives the output up to the cap", {"keep_cut": True})]:
        seen, bad = check(*model(True, **kw))
        print(f"  {'OK  ' if bad else 'FAIL'} {name}: {'counterexample found: ' + bad[0] if bad else 'no counterexample'}")
        ok &= bad is not None
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
