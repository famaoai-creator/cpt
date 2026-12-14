"""A child's process group is stopped by its id only while that id still names its group.

Code: src/stdio_rpc.rs `Lines::ended`, `Lines::reaped`, `Lines::finish`, `Lines::stop`
  (and src/platform.rs `end`, which asks the group to end (TERM), gives it until a time, and
  stops the group before it reaps, or at once when the child is reaped in that time)
Property: cpt never sends a group signal by the child's id once that id may name another
  process's group (G1). The id names the child's group while the child is unreaped (a
  zombie keeps it) or while any of its group is left; once the child is reaped and its group
  is empty, the system may give the id to a new process that heads a group of its own.
Result: holds in every reachable state. Before, `Lines::ended` reaped the child and left its
  group for later: `finish` or the drop's `stop` then signalled the group by the id, however
  long after (`cpt ask` checks `ended` while it waits for the launch record and after a
  failed turn, and closes the session minutes later). The group's helper may end, and the
  id be reused, in between. The same holds for `end`'s grace: a child that ends when asked
  is reaped during the grace, and a group kill left for the grace's end (the variant) may
  hit a reused id.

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


def end_model(stop_at_reap):
    """`platform::end(child, until)`: TERM to the group, a grace in which the child may be
    reaped, then the kill. The child and the helper may take the TERM and end, or not."""
    # state: child, helper, id reused, caller ("idle", "grace", "reaped", "done"), hit
    init = ("run", "run", False, "idle", False)

    def group_signal(helper, reused):
        return ("run" if reused and helper == "run" else "gone"), reused

    def actions(st):
        child, helper, reused, pc, hit = st
        out = []
        if child == "run":
            out.append(("child ends (zombie)", ("zombie", helper, reused, pc, hit)))
        if helper == "run":
            out.append(("helper ends", (child, "gone", reused, pc, hit)))
        if child == "reaped" and helper == "gone" and not reused:
            out.append(("the system gives the id to a new group", (child, helper, True, pc, hit)))
        if pc == "idle" and child == "run":
            # The TERM finds the group while the child is unreaped: never another's.
            out.append(("C: end: ask the group (TERM)", (child, helper, reused, "grace", hit)))
        if pc == "idle" and child == "zombie":
            h, x = group_signal(helper, reused)
            out.append(("C: end finds it ended: reap, stop the group at once", ("reaped", h, reused, "done", hit or x)))
        if pc == "grace":
            if child == "zombie":
                if stop_at_reap:
                    h, x = group_signal(helper, reused)
                    out.append(("C: reaped in the grace: stop the group at once", ("reaped", h, reused, "done", hit or x)))
                else:
                    out.append(("C: reaped in the grace", ("reaped", helper, reused, "reaped", hit)))
            if child == "run":
                h, x = group_signal(helper, reused)
                out.append(("C: the grace is over: kill the group, reap", ("reaped", h, reused, "done", hit or x)))
        if pc == "reaped":
            h, x = group_signal(helper, reused)
            out.append(("C: the grace is over: kill the group by the id", (child, h, reused, "done", hit or x)))
        return out

    def invariant(st):
        return "G1: a group signal hit another process's group" if st[4] else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("G1 a group is signalled by the child's id only while the id names it")
    ok &= not report("before: ended reaps, the group is stopped later (expect G1)", check(*model(stop_at_reap=False)))
    ok &= report("Lines: the group is stopped when the child is reaped, and never by its id after", check(*model(stop_at_reap=True)))
    ok &= not report("variant: end reaps in its grace and kills the group by the id later (expect G1)", check(*end_model(stop_at_reap=False)))
    ok &= report("end: TERM, the grace, the group stopped at once when the child is reaped in it", check(*end_model(stop_at_reap=True)))
    sys.exit(0 if ok else 1)
