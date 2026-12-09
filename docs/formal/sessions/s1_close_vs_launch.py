"""S1: `cpt close` and `cpt run` on the same compartment at once (src/life.rs close,
src/cli/launch.rs, src/run.rs plan).

Launch (cpt run), one step per file operation:
  plan      run::plan reads the label: not active -> refused.
  start     life::start_with appends the `start` line to the audit log.
  confirm   (fix) life::confirm_start reads the label again: not active -> appends `end`
            and refuses; active -> on.
  exec      platform::exec: the agent runs (until it ends: `end` appended).
Close (cpt close), one step per file operation:
  check1    life::runs: a run of the compartment with no end -> refused (nothing changed).
  closing   set_status(Closing) (only when the label says active).
  check2    (fix) life::runs again: a run with no end -> refused, the label stays closing.
  remove    the memory and credentials are removed (remove_dir_all ...).
  closed    set_status(Closed).

Invariant: no agent of the compartment runs while its memory is removed or after it is
closed (the close removes what a live session uses, and the session goes on in a closed
compartment).
`fixed=False` is the code before the fix (no confirm, no check2): a counterexample.
`confirm_only=True`: the launch confirms, close checks only before marking (not enough).
`revert=True` is the other repair one might try: the launch confirms as fixed, but close
checks after marking closing and puts the label back to active when it finds a run (so a
refused close changes nothing). With two closes it fails: one close reverts while the other
removes.
"""
import sys
import os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report


def model(fixed, launches=("L1", "L2"), closes=("C1", "C2"), revert=False, confirm_only=False):
    procs = launches + closes
    # state: (status, running(frozenset of launches with start and no end), removed, pcs)
    init = ("active", frozenset(), False, tuple("begin" for _ in procs))

    def actions(s):
        status, running, removed, pcs = s
        out = []
        for k, p in enumerate(procs):
            pc = pcs[k]

            def go(new_pc, *, status=status, running=running, removed=removed, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                out.append((f"{p}: {label}", (status, running, removed, pcs2)))

            if p in launches:
                if pc == "begin":
                    if status == "active":
                        go("start", label="plan: label active")
                    else:
                        go("done", label=f"plan: label {status}, refused")
                elif pc == "start":
                    go("confirm" if (fixed or revert or confirm_only) else "agent", running=running | {p}, label="append start")
                elif pc == "confirm":
                    if status == "active":
                        go("agent", label="confirm: label still active, exec the agent")
                    else:
                        go("done", running=running - {p}, label=f"confirm: label {status}, append end, refused")
                elif pc == "agent":
                    go("done", running=running - {p}, label="the agent ends (append end)")
            else:
                if pc == "begin":
                    if status == "closed":
                        go("done", label="already closed")
                    elif running:
                        go("done", label=f"check: {sorted(running)} running, refused")
                    else:
                        go("closing", label="check: nothing running")
                elif pc == "closing":
                    if status == "active":
                        go(("check2-mine" if revert else "check2") if (fixed or revert) else "remove", status="closing", label="label := closing")
                    else:
                        go("check2" if (fixed or revert) else "remove", label=f"label is {status}, left")
                elif pc in ("check2", "check2-mine"):
                    if running:
                        if pc == "check2-mine":
                            go("done", status="active", label=f"check: {sorted(running)} running, label := active, refused")
                        else:
                            go("done", label=f"check again: {sorted(running)} running, refused (label stays closing)")
                    else:
                        go("remove", label="check again: nothing running")
                elif pc == "remove":
                    go("closed", removed=True, label="remove memory and credentials")
                elif pc == "closed":
                    go("done", status="closed", label="label := closed")
        return out

    def invariant(s):
        status, running, removed, pcs = s
        agents = [p for p, pc in zip(procs, pcs) if p in launches and pc == "agent"]
        if agents and (removed or status == "closed"):
            return f"{agents} runs while the compartment's memory is removed (label {status})"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("S1 cpt close and cpt run at once: no agent runs in a compartment being closed")
    ok &= not report("before the fix (expect a counterexample)", check(*model(fixed=False)))
    ok &= not report("launch confirms, close reverts to active when it finds a run (expect a counterexample)", check(*model(fixed=False, revert=True)))
    ok &= not report("launch confirms, close checks only before marking (expect a counterexample)", check(*model(fixed=False, confirm_only=True)))
    ok &= report("with the fix: launch confirms after its start, close checks after closing", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
