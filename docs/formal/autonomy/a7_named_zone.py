"""A7: a named time zone (src/autonomy/zone.rs `Zone::offset_at`, `Policy::local`): the local
day and minute a rule is judged by (`daily`, `hours`) come from the zone's offset at the
moment of the decision, also in a process that loaded the policy before summer time began.

A toy calendar: a day is DAY ticks; the zone's offset is 0 before CHANGE and SHIFT after it
(summer time begins). Processes load the policy at any time, then decide at any later time.
A live decision under `daily = 1` is taken only when no live decision is recorded for the
day the process computes; the ledger keeps that day.

Invariants:
  * the day a decision records is its true local day (the zone's offset at that moment);
  * at most one live decision per true local day (`daily = 1` holds across the change).

Known-bad variant: the offset taken once at load (a naive port of the fixed offset): a
process loaded before the change judges after it by the old offset.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DAY = 4
CHANGE = 6
SHIFT = 1
MAX_CLOCK = 11
PROCS = ("P1", "P2")


def offset_at(t):
    return SHIFT if t >= CHANGE else 0


def true_day(t):
    return (t + offset_at(t)) // DAY


def model(per_moment=True):
    # state: (clock, loads: per process the load time or None, ledger: ((time, day), ...))
    init = (0, tuple(None for _ in PROCS), ())

    def actions(s):
        clock, loads, ledger = s
        out = []
        if clock < MAX_CLOCK:
            out.append(("clock moves on", (clock + 1, loads, ledger)))
        for k, p in enumerate(PROCS):
            if loads[k] is None:
                out.append((f"{p}: loads the policy at {clock}", (clock, loads[:k] + (clock,) + loads[k + 1:], ledger)))
                continue
            off = offset_at(clock) if per_moment else offset_at(loads[k])
            day = (clock + off) // DAY
            if not any(d == day for _, d in ledger):
                out.append((f"{p}: decides live at {clock} (day {day})", (clock, loads, ledger + ((clock, day),))))
        return out

    def invariant(s):
        _, _, ledger = s
        for t, d in ledger:
            if d != true_day(t):
                return f"the decision at {t} recorded day {d}, its local day is {true_day(t)}"
        days = [true_day(t) for t, _ in ledger]
        if len(days) != len(set(days)):
            return f"two live decisions on one local day: {ledger}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A7 named time zones: rules judged by the local time of the moment")
    ok &= not report("the offset taken at load (expect a counterexample)", check(*model(per_moment=False)))
    ok &= report("the offset read at each moment", check(*model()))
    sys.exit(0 if ok else 1)
