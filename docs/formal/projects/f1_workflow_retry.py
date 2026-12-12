"""F1: `cpt-workflow retry` never starts a second launch of a Work revision while an earlier
launch of it may still run (projects/workflow/src/main.rs).

The tables are in cpt's store (`cpt store`): a step is one store request (a query, or one
`tx` of statements kept only if every expectation holds) or one cpt call.

Steps:
  run    ("run" arm of main):  acquire the lease, then reserve in one store `tx`: an insert of the
           attempt (a fresh reference, phase 'launching') that must change one row (ON
           CONFLICT DO NOTHING: refused when the revision has an attempt).
         launch: `cpt ask --ref <ref>`: the launch's start line in the audit log (status
           'running'), then later its end line ('ended'; 'aborted' is the same here: the
           agent's process is gone).
         ready: `UPDATE attempts SET phase='ready' ... WHERE reference=? AND phase='launching'`.
  retry  ("retry" arm):  read: `attempt(&db, ...)` outside any transaction (the reference);
         audit: `cpt sessions --ref <ref>` (`audit_runs`), a snapshot of that ref's launches;
         recheck: `retire_attempt` reads the attempt again (a query) and refuses unless it is
           the one whose launches it saw, phase 'launching' with no run, the snapshot is not
           empty and every launch in it is over;
         retire: one store `tx`: a guard that the attempt with that reference is still
           'launching' with no run (rows: true), then the deletes. Between recheck and retire
           the launch may record 'ready'.
Any run may stop between its steps (a crash, or `cpt ask` failing before it starts).

Invariants: never two launches of the same Work revision running at once; and an attempt
recorded 'ready' (a confirmed success, to be submitted) is never retired.

`fixed=True`: retire also refuses when the attempt it reads in its transaction is not the one
whose launches it saw (the reference it read before `cpt sessions --ref`).
Known-bad variants: the code before that fix (two retries at once), without the empty-snapshot
check, one that takes a running launch as over, and one whose retire `tx` deletes by
reference without the guard (the check made only at recheck, outside the transaction).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

RUNS = ("A", "B", "C")
RETRIES = ("T1", "T2")


def model(ref_check=True, empty_check=True, running_is_over=False, guard_in_tx=True, lease=True, race=True):
    procs = RUNS + RETRIES
    # state: (attempt: None | (ref, phase), next_ref, launches: tuple of (ref, status),
    #         pcs, seen: per process (ref or 0), snap: per process (tuple of statuses or None),
    #         lost: a 'ready' attempt was retired,
    #         leases: refs whose recorder is live (taken before the launch, released when the
    #         recording ends; expiring by itself when the process dies — modelled as exact),
    #         owners: ref -> the run process recording it,
    #         raced: an attempt was retired while its recorder could still write 'ready')
    init = (None, 1, (), tuple("start" for _ in procs), tuple(0 for _ in procs), tuple(None for _ in procs), False, (), (), False)

    def actions(s):
        attempt, nxt, launches, pcs, seen, snap, lost, leases, owners, raced = s
        out = []
        L = dict(launches)
        lease_set = set(leases)
        owner_map = dict(owners)
        for k, p in enumerate(procs):
            pc = pcs[k]

            def go(new_pc, label, attempt=attempt, nxt=nxt, L=L, seen_k=seen[k], snap_k=snap[k], lost=lost, lease_set=lease_set, owner_map=owner_map, raced=raced):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                seen2 = seen[:k] + (seen_k,) + seen[k + 1:]
                snap2 = snap[:k] + (snap_k,) + snap[k + 1:]
                out.append((f"{p}: {label}", (attempt, nxt, tuple(sorted(L.items())), pcs2, seen2, snap2, lost, tuple(sorted(lease_set)), tuple(sorted(owner_map.items())), raced)))

            if p in RUNS:
                if pc == "start":
                    if attempt is None:
                        ls = set(lease_set) | ({nxt} if lease else set())
                        go("reserved", f"reserve attempt R{nxt} (phase launching)" + (", recorder lease taken" if lease else ""), attempt=(nxt, "launching"), nxt=nxt + 1, seen_k=nxt, lease_set=ls, owner_map={**owner_map, nxt: k})
                    else:
                        go("done", "start_attempt refused: the revision has an attempt", lease_set=lease_set - ({seen[k]} if lease else set()))
                elif pc == "reserved":
                    r = seen[k]
                    go("launched", f"cpt ask --ref R{r}: start line (running)", L={**L, r: "running"})
                    go("done", "stops before cpt ask starts a launch (the lease expires)", lease_set=lease_set - {r})
                elif pc == "launched":
                    r = seen[k]
                    go("ended", f"launch of R{r}: end line (ended)", L={**L, r: "ended"})
                elif pc == "ended":
                    r = seen[k]
                    a = (r, "ready") if attempt == (r, "launching") else attempt
                    go("done", f"UPDATE phase='ready' WHERE reference=R{r}, lease released", attempt=a, lease_set=lease_set - {r})
                    go("done", "stops before recording ready (the lease expires)", lease_set=lease_set - {r})
            else:
                if pc == "start":
                    if attempt is None:
                        go("done", "no attempt")
                    else:
                        go("audit", f"read attempt R{attempt[0]}", seen_k=attempt[0])
                elif pc == "audit":
                    r = seen[k]
                    runs = tuple(v for ref, v in sorted(L.items()) if ref == r)
                    go("recheck", f"cpt sessions --ref R{r}: {list(runs)}", snap_k=runs)
                elif pc == "recheck":
                    runs = snap[k]
                    over = ("ended", "running") if running_is_over else ("ended",)
                    ok = (
                        attempt is not None
                        and attempt[1] == "launching"
                        and (not ref_check or attempt[0] == seen[k])
                        and (not empty_check or len(runs) > 0)
                        and all(x in over for x in runs)
                        and (not lease or attempt[0] not in lease_set)
                    )
                    if ok:
                        # The tx's guard names the attempt read again (`state.reference`).
                        go("retire", f"retire_attempt: R{attempt[0]} read again, launching, its launches over", seen_k=attempt[0])
                    else:
                        go("done", "retire_attempt refused")
                elif pc == "retire":
                    r = seen[k]
                    if guard_in_tx:
                        hit = attempt == (r, "launching")
                    else:
                        hit = attempt is not None and attempt[0] == r
                    if hit:
                        recorder = owner_map.get(r)
                        active = recorder is not None and pcs[recorder] != "done"
                        go("done", f"tx: retires R{r} ({attempt[1]})", attempt=None, lost=lost or attempt[1] == "ready", raced=raced or active)
                    else:
                        go("done", "tx: the guard does not hold, nothing kept")
        return out

    def invariant(s):
        _, _, launches, _, _, _, lost, _, _, raced = s
        running = [f"R{r}" for r, v in launches if v == "running"]
        if len(running) > 1:
            return f"two launches of one revision run at once: {running}"
        if lost:
            return "an attempt recorded ready (a confirmed success) was retired"
        if raced and race:
            return "an attempt was retired while its recorder could still write ready"
        return None

    return init, actions, invariant


def recovery_model(reserve_first=False):
    """One transient fault, then a healthy store, no competitors and a retry.
    The concurrency model above collapses lease acquisition and reservation on success.
    Here the plan, if any, must survive until acquisition and reservation both succeed.
    """
    init = ("choose", None, None, False)

    def actions(s):
        pc, original, phase, held = s
        if pc == "choose":
            return [(start, ("first", start, start, False)) for start in ("absent", "planned")]
        if pc == "first":
            current = "launching" if reserve_first else phase
            return [("lease read fails", ("retry", original, current, False)),
                    ("lease CAS fails", ("retry", original, current, False)),
                    ("CAS committed, reply lost", ("expire", original, current, True)),
                    ("lease acquired", ("reserve", original, current, True))]
        if pc == "expire":
            return [("lease expires", ("retry", original, phase, False))]
        if pc == "reserve":
            return [("transaction refused, release lease", ("retry", original, phase, False))]
        if pc == "retry" and not held and phase in ("absent", "planned"):
            return [("healthy retry takes lease", ("commit", original, phase, True))]
        if pc == "commit" and held:
            return [("reserve with original plan", ("done", original, "launching", True))]
        return []

    def invariant(s):
        pc, original, phase, held = s
        if pc == "done":
            if phase != "launching" or not held:
                return "reservation without recorder"
        elif not actions(s):
            return "retry blocked after recovery"
        elif pc == "retry" and phase != original:
            return "lost the original plan"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F1 cpt-workflow retry: no second launch while one may still run")
    # The transactional guards must carry the invariant even when the lease does not
    # protect (it expires by itself when the recorder outlives it): the mutants are
    # checked without it. The lease itself is one more gate in front of them.
    # Without the lease, retiring between the launch's end and its recording is the
    # (pre-fix) design: `race=False` leaves it out of the invariant so the mutants show
    # the violations they target.
    ok &= not report("before the fix: retire re-reads the attempt but not which one (expect a counterexample)", check(*model(ref_check=False, lease=False, race=False)))
    ok &= not report("without the empty-snapshot check (expect a counterexample)", check(*model(empty_check=False, lease=False, race=False)))
    ok &= not report("a running launch taken as over (expect a counterexample)", check(*model(running_is_over=True, lease=False, race=False)))
    ok &= not report("the retire tx deletes by reference without its guard (expect a counterexample)", check(*model(guard_in_tx=False, lease=False, race=False)))
    ok &= report("with the fix: retire only the attempt whose launches were seen, guarded in its tx", check(*model(lease=False, race=False)))
    ok &= not report("without the recorder lease: retired between the launch's end and its recording (expect a counterexample)", check(*model(lease=False, race=True)))
    ok &= report("with the recorder lease: no retirement while the recorder may still write", check(*model(lease=True, race=True)))
    ok &= not report("reserve before lease acquisition strands a revision (expect a counterexample)", check(*recovery_model(True)))
    ok &= report("after one transient failure a healthy retry reserves the same revision", check(*recovery_model()))
    sys.exit(0 if ok else 1)
