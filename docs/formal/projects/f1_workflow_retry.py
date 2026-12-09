"""F1: `cpt-workflow retry` never starts a second launch of a Work revision while an earlier
launch of it may still run (projects/workflow/src/main.rs).

Steps (one step = one SQLite transaction or one cpt call):
  run    ("run" arm of main):  reserve: one IMMEDIATE transaction, `start_attempt`/`prepare`:
           if the revision has no attempt, insert one (a fresh reference, phase 'launching');
           otherwise refused.
         launch: `cpt ask --ref <ref>`: the launch's start line in the audit log (status
           'running'), then later its end line ('ended'; 'aborted' is the same here: the
           agent's process is gone).
         ready: `UPDATE attempts SET phase='ready' ... WHERE reference=?`.
  retry  ("retry" arm):  read: `attempt(&db, ...)` outside any transaction (the reference);
         audit: `cpt sessions --ref <ref>` (`audit_runs`), a snapshot of that ref's launches;
         retire: `retire_attempt`, one IMMEDIATE transaction that reads the attempt again,
           refuses unless phase 'launching' with no run, the snapshot is not empty and every
           launch in it is over; then deletes the attempt (the revision may run again).
Any run may stop between its steps (a crash, or `cpt ask` failing before it starts).

Invariant: never two launches of the same Work revision running at once.

`fixed=True`: retire also refuses when the attempt it reads in its transaction is not the one
whose launches it saw (the reference it read before `cpt sessions --ref`).
Known-bad variants: the code before that fix (two retries at once), without the empty-snapshot
check, and one that takes a running launch as over.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

RUNS = ("A", "B", "C")
RETRIES = ("T1", "T2")


def model(ref_check=True, empty_check=True, running_is_over=False):
    procs = RUNS + RETRIES
    # state: (attempt: None | (ref, phase), next_ref, launches: tuple of (ref, status),
    #         pcs, seen: per process (ref or 0), snap: per process (tuple of statuses or None))
    init = (None, 1, (), tuple("start" for _ in procs), tuple(0 for _ in procs), tuple(None for _ in procs))

    def actions(s):
        attempt, nxt, launches, pcs, seen, snap = s
        out = []
        L = dict(launches)
        for k, p in enumerate(procs):
            pc = pcs[k]

            def go(new_pc, label, attempt=attempt, nxt=nxt, L=L, seen_k=seen[k], snap_k=snap[k]):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                seen2 = seen[:k] + (seen_k,) + seen[k + 1:]
                snap2 = snap[:k] + (snap_k,) + snap[k + 1:]
                out.append((f"{p}: {label}", (attempt, nxt, tuple(sorted(L.items())), pcs2, seen2, snap2)))

            if p in RUNS:
                if pc == "start":
                    if attempt is None:
                        go("reserved", f"reserve attempt R{nxt} (phase launching)", attempt=(nxt, "launching"), nxt=nxt + 1, seen_k=nxt)
                    else:
                        go("done", "start_attempt refused: the revision has an attempt")
                elif pc == "reserved":
                    r = seen[k]
                    go("launched", f"cpt ask --ref R{r}: start line (running)", L={**L, r: "running"})
                    go("done", "stops before cpt ask starts a launch")
                elif pc == "launched":
                    r = seen[k]
                    go("ended", f"launch of R{r}: end line (ended)", L={**L, r: "ended"})
                elif pc == "ended":
                    r = seen[k]
                    a = (r, "ready") if attempt == (r, "launching") else attempt
                    go("done", f"UPDATE phase='ready' WHERE reference=R{r}", attempt=a)
                    go("done", "stops before recording ready")
            else:
                if pc == "start":
                    if attempt is None:
                        go("done", "no attempt")
                    else:
                        go("audit", f"read attempt R{attempt[0]}", seen_k=attempt[0])
                elif pc == "audit":
                    r = seen[k]
                    runs = tuple(v for ref, v in sorted(L.items()) if ref == r)
                    go("retire", f"cpt sessions --ref R{r}: {list(runs)}", snap_k=runs)
                elif pc == "retire":
                    runs = snap[k]
                    over = ("ended", "running") if running_is_over else ("ended",)
                    ok = (
                        attempt is not None
                        and attempt[1] == "launching"
                        and (not ref_check or attempt[0] == seen[k])
                        and (not empty_check or len(runs) > 0)
                        and all(x in over for x in runs)
                    )
                    if ok:
                        go("done", f"retire_attempt: retires R{attempt[0]}", attempt=None)
                    else:
                        go("done", "retire_attempt refused")
        return out

    def invariant(s):
        _, _, launches, _, _, _ = s
        running = [f"R{r}" for r, v in launches if v == "running"]
        return f"two launches of one revision run at once: {running}" if len(running) > 1 else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F1 cpt-workflow retry: no second launch while one may still run")
    ok &= not report("before the fix: retire re-reads the attempt but not which one (expect a counterexample)", check(*model(ref_check=False)))
    ok &= not report("without the empty-snapshot check (expect a counterexample)", check(*model(empty_check=False)))
    ok &= not report("a running launch taken as over (expect a counterexample)", check(*model(running_is_over=True)))
    ok &= report("with the fix: retire only the attempt whose launches were seen", check(*model()))
    sys.exit(0 if ok else 1)
