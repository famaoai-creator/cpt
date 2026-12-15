"""A child's process group is stopped by its id only while that id still names its group.

Code: src/stdio_rpc.rs `Lines::ended`, `Lines::reaped`, `Lines::finish`, `Lines::stop`
  (and src/platform.rs `end`, which asks the group to end (TERM), gives the whole group until
  a time, and kills the group before it reaps; a child reaped in that time leaves the rest
  of its group the rest of the time, killed at its end only when just seen alive;
  and `end_all`, which stops the group of a child it finds ended at once, not after the
  other children's time;
  and src/seam/video.rs `Worker`'s drop, which ends an unreaped worker through `end` at once
  and leaves alone a worker that `Encoder::finish` already reaped)
Property: cpt never sends a group signal by the child's id once that id may name another
  process's group (G1). The id names the child's group while the child is unreaped (a
  zombie keeps it) or while any of its group is left; once the child is reaped and its group
  is empty, the system may give the id to a new process that heads a group of its own.
Result: holds in every reachable state. Before, `Lines::ended` reaped the child and left its
  group for later: `finish` or the drop's `stop` then signalled the group by the id, however
  long after (`cpt ask` checks `ended` while it waits for the launch record and after a
  failed turn, and closes the session minutes later). The group's helper may end, and the
  id be reused, in between. The same holds for `end`'s grace: a child that ends when asked
  is reaped during the grace, and a group kill left for the grace's end without looking
  (the variant) may hit a reused id. Killing the group at once when its head is reaped
  (G2's variant) keeps G1 but takes the grace from the rest of the group: a wrapper script
  ends at once on the TERM, and the `cpt ask` it ran was killed before it stopped its agent.

The child runs with a helper in its group. The helper may end on its own; the child may
end (a zombie). The caller may ask `ended` (reaps a zombie), and later stop the session
(`finish` or the drop). The system may reuse the id once the child is reaped and the helper
gone.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(stop_at_reap):
    # state: child ("run", "zombie", "reaped"), helper ("run", "gone"), id reused,
    #        caller ("idle", "done"), the session's `stopped` flag, a signal hit another group
    init = ("run", "run", False, "idle", False, False)

    def group_signal(helper, reused):
        """`platform::stop(id, Tree)`: kills the helper while the id names its group; hits
        another process's group once the id was reused."""
        return ("run" if reused and helper == "run" else "gone"), reused

    def actions(st):
        child, helper, reused, pc, stopped, hit = st
        out = []
        if child == "run":
            out.append(("child ends (zombie)", ("zombie", helper, reused, pc, stopped, hit)))
        if helper == "run":
            out.append(("helper ends", (child, "gone", reused, pc, stopped, hit)))
        if child == "reaped" and helper == "gone" and not reused:
            out.append(("the system gives the id to a new group", (child, helper, True, pc, stopped, hit)))
        if pc == "idle":
            # `ended`: reap a zombie.
            if child == "zombie" and not stopped:
                if stop_at_reap:
                    h, x = group_signal(helper, reused)
                    out.append(("C: ended: reap, stop the group at once", ("reaped", h, reused, pc, True, hit or x)))
                else:
                    out.append(("C: ended: reap", ("reaped", helper, reused, pc, stopped, hit)))
            # `finish` / drop: stop the group unless the session already stopped it.
            if not stopped:
                h, x = group_signal(helper, reused)
                out.append(("C: finish/drop: stop the group, reap", ("reaped", h, reused, "done", True, hit or x)))
            else:
                out.append(("C: finish/drop: nothing left to signal", (child, helper, reused, "done", stopped, hit)))
        return out

    def invariant(st):
        return "G1: a group signal hit another process's group" if st[5] else None

    return init, actions, invariant


def end_model(after_reap, found_ended="at_once"):
    """`platform::end(child, until)`: TERM to the group, a grace in which the child may be
    reaped, then the kill. The child and the helper may take the TERM and end, or not.
    `after_reap`, once the child is reaped in the grace: "seen" (the code) the rest of the
    group keeps the grace, and is killed at its end only when just seen alive; "at_once" the
    group is killed then (the variant: a wrapper's helper loses its grace, G2); "blind" it is
    killed by the id at the grace's end, seen or not (the variant: G1).
    `found_ended`, a child found ended when it is to be asked (`end_all` looks at each child
    before it waits for any): "at_once" (the code) it is reaped and its group stopped then;
    "later" it is reaped then and its group is killed by the id after the other children's
    time (the variant: G1)."""
    # state: child, helper, id reused, caller ("idle", "grace", "rest", "done"), the grace is
    #        over, a signal hit another group, the helper was killed in its grace
    init = ("run", "run", False, "idle", False, False, False)

    def group_signal(helper, reused):
        return ("run" if reused and helper == "run" else "gone"), reused

    def actions(st):
        child, helper, reused, pc, over, hit, cut = st
        out = []
        if child == "run":
            out.append(("child ends (zombie)", ("zombie", helper, reused, pc, over, hit, cut)))
        if helper == "run":
            out.append(("helper ends", (child, "gone", reused, pc, over, hit, cut)))
        if child == "reaped" and helper == "gone" and not reused:
            out.append(("the system gives the id to a new group", (child, helper, True, pc, over, hit, cut)))
        if pc in ("grace", "rest", "later") and not over:
            out.append(("the grace is over", (child, helper, reused, pc, True, hit, cut)))
        if pc == "idle" and child == "run":
            # The TERM finds the group while the child is unreaped: never another's.
            out.append(("C: end: ask the group (TERM)", (child, helper, reused, "grace", over, hit, cut)))
        if pc == "idle" and child == "zombie":
            if found_ended == "later":
                out.append(("C: end finds it ended: reap, leave its group for after the others", ("reaped", helper, reused, "later", over, hit, cut)))
            else:
                h, x = group_signal(helper, reused)
                out.append(("C: end finds it ended: reap, stop the group at once", ("reaped", h, reused, "done", over, hit or x, cut)))
        if pc == "later" and over:
            h, x = group_signal(helper, reused)
            out.append(("C: the others' time is over: kill the group by the id", (child, h, reused, "done", over, hit or x, cut)))
        if pc == "grace":
            if child == "zombie":
                if after_reap == "at_once":
                    h, x = group_signal(helper, reused)
                    out.append(("C: reaped in the grace: stop the group at once", ("reaped", h, reused, "done", over, hit or x, cut or (helper == "run" and not over))))
                else:
                    out.append(("C: reaped in the grace; the rest keeps it", ("reaped", helper, reused, "rest", over, hit, cut)))
            if child == "run" and over:
                h, x = group_signal(helper, reused)
                out.append(("C: the grace is over: kill the group, reap", ("reaped", h, reused, "done", over, hit or x, cut)))
        if pc == "rest":
            if after_reap == "blind":
                if over:
                    h, x = group_signal(helper, reused)
                    out.append(("C: the grace is over: kill the group by the id", (child, h, reused, "done", over, hit or x, cut)))
            else:
                # One step: the group is seen alive (its id cannot be another's while any of
                # it is left), then killed if the grace is over; seen gone, it is left alone.
                if helper == "gone":
                    out.append(("C: the group is seen gone: nothing to stop", (child, helper, reused, "done", over, hit, cut)))
                elif over:
                    h, x = group_signal(helper, reused)
                    out.append(("C: seen alive, the grace is over: kill the group", (child, h, reused, "done", over, hit or x, cut)))
        return out

    def invariant(st):
        if st[5]:
            return "G1: a group signal hit another process's group"
        if st[6]:
            return "G2: the rest of the group was killed before its grace was over"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("G1 a group is signalled by the child's id only while the id names it")
    ok &= not report("before: ended reaps, the group is stopped later (expect G1)", check(*model(stop_at_reap=False)))
    ok &= report("Lines: the group is stopped when the child is reaped, and never by its id after", check(*model(stop_at_reap=True)))
    ok &= not report("variant: end reaps in its grace and kills the group by the id later (expect G1)", check(*end_model("blind")))
    ok &= not report(
        "variant: end_all finds a child ended, reaps it, and kills its group after the others' time (expect G1)",
        check(*end_model("seen", found_ended="later")),
    )
    print("G2 a group asked to end has the whole grace, though its head ends first (and G1)")
    ok &= not report("variant: end kills the group at once when its head is reaped in the grace (expect G2)", check(*end_model("at_once")))
    ok &= report("end: TERM, the grace for the whole group, killed at its end only when seen alive", check(*end_model("seen")))
    sys.exit(0 if ok else 1)
