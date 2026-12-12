"""A6: loops the OS runs (crates/cpt-services/src/loops.rs: Record, Stall;
src/loops.rs: `run`, `launch`, `update`, `inform_stalled`;
src/cli/loops.rs: `cpt loop run`, `cpt loop schedule install`).

The OS starts `cpt loop run x` every `every`; starts may overlap (a slow run, a timer that
fires twice, a person running it by hand). One run is, each step atomic:

  lock:    try_lock(<state>/loops/x.lock)          -> held by another: skipped
  check:   held(all | compartment:<c> | loop:x)?  -> skipped (and unlock)
  start:   record.started_at (under the records lock)
  program: runs; past `timeout` it is killed       (the clock moves meanwhile)
  finish:  record: ok -> ok_at, failures = 0; else failures += 1 (under the records lock)
  unlock
  inform:  each stalled loop: an `inform` with subject loop:x:<since>:<min(failures,2)>,
           unless one with that subject exists

Meanwhile anyone may hold the loop, and the person may install its schedule, which sets
`installed_at` in the same record (under the records lock). The watch (`cpt loop watch`, its
own OS job) looks at any time, as often as it likes: it runs the same inform as a run's end,
so a stall is told even when no run of any loop comes by after it.

Invariants:
  * at most one program of the loop runs at once;
  * after a hold, at most the run that had already passed its check starts its program;
  * no program runs past its timeout;
  * a stall is told at most once (per stall: its since and failures), the watch and the
    runs telling at once included;
  * a stall the watch looked at is told;
  * a record update is not lost (installed_at survives a run finishing at the same time).

Known-bad variants: the hold checked before the lock (the code's first version: two runs
past the check both start after a hold, one after the other), no run lock, no timeout,
inform without the subject check, a record updated without its lock (read, then write), a
watch that looks without telling (the code before `cpt loop watch`: no one tells a stall
that no later run sees).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

RUNS = ("R1", "R2")
TIMEOUT = 2
MAX_CLOCK = 4


def model(run_lock=True, timeout=True, inform_dedupe=True, record_lock=True, hold_under_lock=True, watch=True):
    # state: clock, held, lock owner, record (installed, failures), told (subjects, count),
    # per run: (pc, started_at, my snapshot of the record for a lock-less update, ok)
    # installer: (pc, snapshot)
    init = (0, False, None, (False, 0), ((), 0), tuple(("check", None, None) for _ in RUNS), ("idle", None), 0, None, False)

    def actions(s):
        clock, held, owner, rec, told, runs, inst, starts_after_hold, held_at, looked = s
        out = []

        def st(**kw):
            d = dict(clock=clock, held=held, owner=owner, rec=rec, told=told, runs=runs, inst=inst, sah=starts_after_hold, held_at=held_at, looked=looked)
            d.update(kw)
            return (d["clock"], d["held"], d["owner"], d["rec"], d["told"], d["runs"], d["inst"], d["sah"], d["held_at"], d["looked"])

        # The watch: one look, atomic under the queue's lock (the subject check and the put).
        if rec[1] >= 2:
            subjects, count = told
            subject = ("x", min(rec[1], 2))
            if not watch:
                out.append(("watch looks (and tells nothing)", st(looked=True)))
            elif subject in subjects and inform_dedupe:
                out.append(("watch: already told", st(looked=True)))
            else:
                out.append(("watch tells the person", st(looked=True, told=(tuple(set(subjects) | {subject}), count + 1))))

        # cpt's watch: with a timeout, a program at its deadline is stopped before time
        # goes on (launch polls every 200ms).
        due = timeout and any(r[0] == "program" and clock - r[1] >= TIMEOUT for r in runs)
        if clock < MAX_CLOCK and not due:
            out.append(("clock", st(clock=clock + 1)))
        if not held:
            out.append(("someone holds loop:x", st(held=True, held_at=clock)))
        # The person installs the schedule: installed_at set in the record.
        ipc, isnap = inst
        if ipc == "idle":
            if record_lock:
                out.append(("install: sets installed_at", st(rec=(True, rec[1]), inst=("done", None))))
            else:
                out.append(("install: reads the record", st(inst=("write", rec))))
        elif ipc == "write":
            out.append(("install: writes installed_at", st(rec=(True, isnap[1]), inst=("done", None))))

        for k, name in enumerate(RUNS):
            pc, started, snap = runs[k]

            def go(new, label, **kw):
                r2 = runs[:k] + (new,) + runs[k + 1:]
                out.append((f"{name}: {label}", st(runs=r2, **kw)))

            if hold_under_lock:
                if pc == "check":
                    go(("lock", None, None), "starts")
                elif pc == "lock":
                    if owner is None or not run_lock:
                        go(("held?", None, None), "locks", owner=name)
                    else:
                        go(("done", None, None), "another runs: skipped")
                elif pc == "held?":
                    if held:
                        go(("done", None, None), "held: skipped, unlocks", owner=None if owner == name else owner)
                    else:
                        go(("program", clock, None), "not held: starts its program", sah=starts_after_hold + (1 if held else 0))
            else:
                if pc == "check":
                    if held:
                        go(("done", None, None), "held: skipped")
                    else:
                        go(("lock", None, None), "not held")
                elif pc == "lock":
                    if owner is None or not run_lock:
                        go(("program", clock, None), "locks, starts its program", owner=name,
                           sah=starts_after_hold + (1 if held else 0))
                    else:
                        go(("done", None, None), "another runs: skipped")
            if pc == "program":
                go(("finish", None, None), "program exits 1")
                if timeout and clock - started >= TIMEOUT:
                    go(("finish", None, None), "killed at its timeout")
            elif pc == "finish":
                if record_lock:
                    go(("inform", None, None), "records the failure", rec=(rec[0], rec[1] + 1), owner=None if owner == name else owner)
                else:
                    go(("write", None, rec), "reads the record", owner=None if owner == name else owner)
            elif pc == "write":
                go(("inform", None, None), "writes the failure", rec=(snap[0], snap[1] + 1))
            elif pc == "inform":
                subjects, count = told
                if rec[1] >= 2:
                    subject = ("x", min(rec[1], 2))
                    if subject in subjects and inform_dedupe:
                        go(("done", None, None), "already told")
                    else:
                        go(("done", None, None), "tells the person", told=(tuple(set(subjects) | {subject}), count + 1))
                else:
                    go(("done", None, None), "nothing stalled")
        return out

    def invariant(s):
        clock, held, owner, rec, told, runs, inst, starts_after_hold, held_at, looked = s
        running = [RUNS[k] for k in range(len(RUNS)) if runs[k][0] == "program"]
        if len(running) > 1:
            return f"two programs run at once: {running}"
        if starts_after_hold > 1:
            return f"{starts_after_hold} programs started after the hold"
        for k in range(len(RUNS)):
            if runs[k][0] == "program" and clock - runs[k][1] > TIMEOUT:
                return f"{RUNS[k]} runs past its timeout"
        if told[1] > len(told[0]):
            return f"a stall told {told[1]} times"
        if inst[0] == "done" and not rec[0]:
            return "installed_at lost"
        if looked and rec[1] >= 2 and not told[0]:
            return "the watch looked at a stall and no one told it"
        return None

    return init, actions, invariant


def notices(split_check=False, compare_title=False):
    """A run and the watch observe the same subject at different exit codes.
    Both must complete. Exactly the observer inserting the notice reports it.
    """
    from itertools import permutations

    # Each observer looks at the queue before acquiring the lock, then puts
    # under the lock. Only the faulty variant relies on the earlier lookup.
    for order in permutations(("look3", "put3", "look4", "put4")):
        if any(order.index("look" + code) > order.index("put" + code) for code in "34"):
            continue
        absent = {}
        title = None
        reports = []
        for action in order:
            code = action[-1]
            if action.startswith("look"):
                absent[code] = title is None
                continue
            created = title is None
            if created:
                title = code
            elif compare_title and title != code:
                return False  # dialog reference conflict interrupts the watch
            if (absent[code] if split_check else created):
                reports.append(code)
        if reports != [title]:
            return False
    return True


if __name__ == "__main__":
    ok = notices() and not notices(split_check=True) and not notices(compare_title=True)
    print("A6 loop notice: changed error and concurrent reporting", ok)
    print("A6 loops: one at a time, a hold stops new runs, bounded runs, a stall told once, no lost record")
    ok &= not report("hold checked before the lock (expect a counterexample)", check(*model(hold_under_lock=False)))
    ok &= not report("no run lock (expect a counterexample)", check(*model(run_lock=False)))
    ok &= not report("no timeout (expect a counterexample)", check(*model(timeout=False)))
    ok &= not report("inform without the subject check (expect a counterexample)", check(*model(inform_dedupe=False)))
    ok &= not report("record written without its lock (expect a counterexample)", check(*model(record_lock=False)))
    ok &= not report("a watch that tells nothing (expect a counterexample)", check(*model(watch=False)))
    ok &= report("cpt loop run and cpt loop watch as in src/loops.rs", check(*model()))
    sys.exit(0 if ok else 1)
