"""A child's process group is stopped by its id only while that id still names its group.

Code: src/stdio_rpc.rs `Lines::ended`, `Lines::reaped`, `Lines::finish`, `Lines::stop`
  (and src/platform.rs `end`, which stops the group before it reaps)
Property: cpt never sends a group signal by the child's id once that id may name another
  process's group (G1). The id names the child's group while the child is unreaped (a
  zombie keeps it) or while any of its group is left; once the child is reaped and its group
  is empty, the system may give the id to a new process that heads a group of its own.
Result: holds in every reachable state. Before, `Lines::ended` reaped the child and left its
  group for later: `finish` or the drop's `stop` then signalled the group by the id, however
  long after (`cpt ask` checks `ended` while it waits for the launch record and after a
  failed turn, and closes the session minutes later). The group's helper may end, and the
  id be reused, in between.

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


if __name__ == "__main__":
    ok = True
    print("G1 a group is signalled by the child's id only while the id names it")
    ok &= not report("before: ended reaps, the group is stopped later (expect G1)", check(*model(stop_at_reap=False)))
    ok &= report("Lines: the group is stopped when the child is reaped, and never by its id after", check(*model(stop_at_reap=True)))
    sys.exit(0 if ok else 1)
