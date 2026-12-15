"""A process group of zombies has no process that runs, though `kill(2)` still finds it.

Code: src/platform.rs `alive`, `launch_groups_alive`, `launch_group_alive`;
  crates/cpt-adapter/src/driver/process.rs `state_answer_alive`, `group_answer_live`,
  `proc_stat_alive`; src/life.rs `wait_gone`, `stop_peers`
Property: once every process of a group is dead, a close may finish even when one or more
  are still zombies awaiting a parent (G0). A zombie still pins its pid and process-group id,
  so this changes only whether work can still run or write, not the pid-reuse guards.
Result: holds with zombie-aware liveness. The existence-only reading (the variant: what
  `kill(pid, 0)` or `kill(-pgid, 0)` answers) leaves the close waiting although nothing in
  the group can run (G0).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(zombie_aware=True):
    """`zombie_aware`: the platform answers whether a process runs. Otherwise it answers
    only whether the process or group still exists, as the raw signal existence check does."""
    # state: leader, helper (run, zombie, gone), closer (wait, done, stuck)
    init = ("run", "run", "wait")

    def actions(st):
        leader, helper, pc = st
        out = []
        if leader == "run":
            out.append(("the leader dies, not yet reaped", ("zombie", helper, pc)))
        if helper == "run":
            out.append(("the helper dies, not yet reaped", (leader, "zombie", pc)))
        if leader == "zombie":
            out.append(("the leader is reaped", ("gone", helper, pc)))
        if helper == "zombie":
            out.append(("the helper is reaped", (leader, "gone", pc)))
        if pc == "wait" and leader != "run" and helper != "run":
            if zombie_aware or (leader == "gone" and helper == "gone"):
                out.append(("C: nothing runs; the close finishes", (leader, helper, "done")))
            else:
                out.append(("C: the group exists but nothing runs; the close waits on", (leader, helper, "stuck")))
        return out

    def invariant(st):
        return "G0: no process of the group runs, but the close waits on" if st[2] == "stuck" else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("G0 once every process of a group is dead, zombies do not keep a close waiting")
    ok &= not report("variant: existence-only liveness (expect G0)", check(*model(zombie_aware=False)))
    ok &= report("zombie-aware process and group liveness", check(*model()))
    sys.exit(0 if ok else 1)
