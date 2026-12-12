"""A9: a loop the OS never starts (crates/cpt-services/src/loops.rs `Record::stall`, the "never started by the OS"
case; on macOS launchd opens the job's log itself and cannot reach an external disk: a job
whose log is under /Volumes ends with exit 78 before cpt runs. cpt now keeps such a log
under ~/Library/Logs/cpt; a job installed before that stays unstarted until installed again).

A toy clock in turns of the loop (EVERY ticks). The person installs the loop at some time;
the OS may start it at its turns, or never. The watch looks at any time. The look applies
`stalled` to the record (installed_at, started_at) and tells once per stall subject.

Invariants:
  * a look more than two turns (and the grace) after the install, with no start, tells
    the person (once);
  * a loop the OS started is never told "never started".

Known-bad variant: only `stall_after` (three turns) counted from the install, as before:
a look between two and three turns after the install tells nothing.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

EVERY = 2
GRACE = 1
STALL_AFTER = 3 * EVERY
MAX_CLOCK = 9


def model(never_started_rule=True):
    # state: clock, installed_at, started_at, os_works, told (count, kinds), looked_late
    init = (0, None, None, None, 0, False)

    def stalled(clock, installed, started):
        if installed is None:
            return None
        if started is None and never_started_rule and clock - installed > 2 * EVERY + GRACE:
            return "never"
        if started is None and clock - installed > STALL_AFTER:
            return "since-install"
        return None

    def actions(s):
        clock, installed, started, works, told, late = s
        out = []
        if clock < MAX_CLOCK:
            out.append(("clock", (clock + 1, installed, started, works, told, late)))
        if installed is None:
            out.append(("install (OS works)", (clock, clock, None, True, told, late)))
            out.append(("install (OS refuses)", (clock, clock, None, False, told, late)))
        elif works and started is None and (clock - installed) % EVERY == 0:
            out.append(("OS starts it", (clock, installed, clock, works, told, late)))
        why = stalled(clock, installed, started)
        is_late = installed is not None and started is None and clock - installed > 2 * EVERY + GRACE
        if why is not None:
            out.append((f"watch tells ({why})", (clock, installed, started, works, 1, late or is_late)))
        else:
            out.append(("watch: nothing to tell", (clock, installed, started, works, told, late or is_late)))
        return out

    def invariant(s):
        clock, installed, started, works, told, late = s
        if late and not told:
            return "the watch looked after two turns with no start and told nothing"
        if started is not None and stalled(clock, installed, started) == "never":
            return "a started loop is called never started"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A9 a loop the OS never starts is told within two turns")
    ok &= not report("only stall_after counted (expect a counterexample)", check(*model(never_started_rule=False)))
    ok &= report("stalled as in src/loops.rs", check(*model()))
    sys.exit(0 if ok else 1)
