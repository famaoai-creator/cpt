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
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

REFRESH = ("read", "log", "write")


def model(before_prune, locked):
    lockstep = (("lock",) if locked else ()) + REFRESH + (("unlock",) if locked else ())
    t_plan = (lockstep if before_prune else ()) + ("prune",) + lockstep
    plans = {"T": t_plan, "R": lockstep}
    procs = ("T", "R")
    # state: (lock, X kept, file(frozenset), ever(bool), idx, locals(read settled, seen))
    init = (None, True, frozenset(), False, (0, 0), ((None, None), (None, None)))

    def actions(st):
        lock, x, f, ever, idx, locs = st
        out = []
        for k, p in enumerate(procs):
            i = idx[k]
            if i >= len(plans[p]):
                continue
            step = plans[p][i]
            got, seen = locs[k]

            def go(*, lock=lock, x=x, f=f, loc=(got, seen), label):
                idx2 = idx[:k] + (i + 1,) + idx[k + 1:]
                out.append((f"{p}: {label}", (lock, x, f, ever or "s" in f, idx2, locs[:k] + (loc,) + locs[k + 1:])))

            if step == "lock":
                if lock is None:
                    go(lock=p, label="lock refresh.lock")
            elif step == "unlock":
                go(lock=None, label="unlock")
            elif step == "read":
                go(loc=(f, seen), label=f"read settled.json {set(f) or '{}'}")
            elif step == "log":
                go(loc=(got, frozenset({"s"}) if x else frozenset()), label="read the log" + (" (X kept)" if x else " (X gone)"))
            elif step == "write":
                go(f=got | seen, loc=(None, None), label=f"write settled.json {set(got | seen) or '{}'}")
            elif step == "prune":
                go(x=False, label="prune: remove segment X")
        return out

    def invariant(st):
        lock, x, f, ever, idx, locs = st
        if ever and "s" not in f:
            return "L1: settled.json lost the settled judgment s (lost update)"
        if idx == (len(plans["T"]), len(plans["R"])) and "s" not in f:
            return "L2: s was never kept, and its lines are pruned"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A4 judgment: the settled record and the pruning of the log")
    ok &= not report("as merged: prune, then refresh (expect s lost)", check(*model(False, False)))
    ok &= not report("refresh before prune, without the lock (expect a lost update)", check(*model(True, False)))
    ok &= report("fixed: refresh before prune, under the lock", check(*model(True, True)))
    sys.exit(0 if ok else 1)
