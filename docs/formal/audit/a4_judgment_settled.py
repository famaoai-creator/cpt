"""A4: a judge's settled record and the pruning of the log (src/judgment.rs refresh,
src/audit.rs prune, called by src/cli/autonomy.rs and src/cli/records.rs).

A judgment is settled when the log holds the judge's `judged` line and, later, the
person's decision on the same subject. `refresh` keeps the settled ones in
<state>/judgment/settled.json, "so a pruned log does not take a judge's record with it".
refresh, one step per system call:
  [lock]  lock(<state>/judgment/refresh.lock)                   (fixed)
  read    read settled.json
  log     audit::read: every kept line (tally adds what it settles)
  write   write settled.json (write_new: a temporary file, then rename)
  [unlock]
prune (one step): remove the sealed segment X (the "pruned" row is appended first).
Segment X holds a judged line and the person's decision: one settled judgment, "s".

Processes: T, the autonomy tick (or `cpt audit prune`), and R, another refresh
(`cpt judgment stats`, a second tick).
  as merged: T = prune; refresh          R = refresh (no lock)
  fixed:     T = refresh; prune; refresh R = refresh, each refresh under the lock
Invariants:
  L1 no lost update: once settled.json holds s, it keeps it
  L2 kept: when both have ended, settled.json holds s
Known-bad variants: the code as merged; the fix without the lock.

A damaged settled.json (process D, one step at any time: the file no longer parses; what it
held is still in its bytes, for a person to repair). The fix (H-1) reads it as an error: that
refresh stops before it writes, its lock is released, and T does not prune (prune_log
refreshes first and removes nothing when that fails).
  L3 cpt never writes over a settled.json it could not read (a refresh that read the file
     before it was damaged writes what it read, s included)
  L2' when all have ended, s is in settled.json, or still in segment X, or in the damaged
      file (which held it when it was damaged)
Known-bad variant: the code before H-1, which read a damaged settled.json as empty and
wrote over it (L3), and so lost s once its lines were pruned (L2').
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

REFRESH = ("read", "log", "write")


DAMAGED = "damaged"
UNREAD = "?"  # what a refresh read from a damaged file it took as empty


def model(before_prune, locked, damage=False, damaged_as_empty=False, check_overwrite=True):
    lockstep = (("lock",) if locked else ()) + REFRESH + (("unlock",) if locked else ())
    t_plan = (lockstep if before_prune else ()) + ("prune",) + lockstep
    plans = {"T": t_plan, "R": lockstep}
    if damage:
        plans["D"] = ("damage",)
    procs = tuple(plans)
    # state: (lock, X kept, file (frozenset, or DAMAGED), ever(bool), idx, locals(read
    #         settled, seen), the damaged file held s, written over while damaged)
    init = (None, True, frozenset(), False, (0,) * len(procs), ((None, None),) * len(procs), False, False)

    def actions(st):
        lock, x, f, ever, idx, locs, held, over = st
        out = []
        for k, p in enumerate(procs):
            i = idx[k]
            if i >= len(plans[p]):
                continue
            step = plans[p][i]
            got, seen = locs[k]

            def go(*, lock=lock, x=x, f=f, loc=(got, seen), held=held, over=over, end=False, label):
                idx2 = idx[:k] + ((len(plans[p]) if end else i + 1),) + idx[k + 1:]
                ever2 = ever or (f != DAMAGED and "s" in f)
                out.append((f"{p}: {label}", (lock, x, f, ever2, idx2, locs[:k] + (loc,) + locs[k + 1:], held, over)))

            if step == "lock":
                if lock is None:
                    go(lock=p, label="lock refresh.lock")
            elif step == "unlock":
                go(lock=None, label="unlock")
            elif step == "read":
                if f != DAMAGED:
                    go(loc=(f, seen), label=f"read settled.json {set(f) or '{}'}")
                elif damaged_as_empty:
                    go(loc=(frozenset({UNREAD}), seen), label="read settled.json: damaged, read as {}")
                else:
                    # An error: this refresh ends, its lock released; T's prune_log stops.
                    go(lock=None if lock == p else lock, loc=(None, None), end=True, label="read settled.json: damaged, an error; nothing written, nothing pruned")
            elif step == "log":
                go(loc=(got, frozenset({"s"}) if x else frozenset()), label="read the log" + (" (X kept)" if x else " (X gone)"))
            elif step == "write":
                new = (got | seen) - {UNREAD}
                go(f=new, loc=(None, None), over=over or UNREAD in got, label=f"write settled.json {set(new) or '{}'}")
            elif step == "prune":
                go(x=False, label="prune: remove segment X")
            elif step == "damage":
                go(f=DAMAGED, held=f != DAMAGED and "s" in f, label="settled.json is damaged" + (" (it held s)" if "s" in f else ""))
        return out

    def invariant(st):
        lock, x, f, ever, idx, locs, held, over = st
        if over and check_overwrite:
            return "L3: cpt wrote over a settled.json it could not read"
        if f == DAMAGED:
            if all(idx[k] == len(plans[p]) for k, p in enumerate(procs)) and not (x or held):
                return "L2': s is neither kept, nor in the log, nor in the damaged file"
            return None
        if not damage and ever and "s" not in f:
            return "L1: settled.json lost the settled judgment s (lost update)"
        if all(idx[k] == len(plans[p]) for k, p in enumerate(procs)) and "s" not in f and not (damage and x):
            return "L2: s was never kept, and its lines are pruned"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A4 judgment: the settled record and the pruning of the log")
    ok &= not report("as merged: prune, then refresh (expect s lost)", check(*model(False, False)))
    ok &= not report("refresh before prune, without the lock (expect a lost update)", check(*model(True, False)))
    ok &= report("fixed: refresh before prune, under the lock", check(*model(True, True)))
    ok &= not report("before H-1: a damaged settled.json read as empty (expect it written over)", check(*model(True, True, True, True)))
    ok &= not report(
        "before H-1, past L3: the damaged file it held s in is written over after the prune (expect s lost)",
        check(*model(True, True, True, True, check_overwrite=False)),
    )
    ok &= report("H-1: a damaged settled.json is an error: nothing written, nothing pruned", check(*model(True, True, True)))
    sys.exit(0 if ok else 1)
