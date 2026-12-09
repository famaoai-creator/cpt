"""S2: run bookkeeping when a pid is reused (src/life.rs running/sweep, src/ask.rs
Session::run and Session::close, src/platform.rs alive/started).

One pid P. At first an old agent runs as P (start time t1) and its launch R_old is in the
log with no end. It crashes (no SessionEnd), so R_old stays unfinished until a sweep.
Then `cpt ask` starts `cpt run` and the system gives it the same pid P (start time t2).
That child either records its launch R_new (pid P, pid_started t2) or fails before
(budget, gate, a log it cannot trust) and exits. `cpt ask` then closes: it waits for the
child, looks for its launch in the log and records its end.
A sweep (`cpt run` of another session, or `cpt close`) runs at any time: for each
unfinished run it asks alive(P), then started(P) (two system calls: on macOS two
programs, `kill -0` and `ps`; `ps` may fail: started() then says None), then decides
and appends `aborted`.

Invariants:
  I1 a sweep never records as aborted a run whose process still runs (a live session would
     look finished: `cpt close` would then remove its memory);
  I2 `cpt ask` records the end of its own launch only (not of an older run that had the
     same pid: that run's crash would read as a normal end, and the ask would report what
     that other launch did).
Variants: `running_fix` (started() unknown counts as running), `ask_fix` (the launch is
matched by pid and by the process's start time, taken when the child is spawned; both must
be known), `old_recorded` (whether R_old's start time was recorded).
"""
import sys
import os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

T1, T2 = "t1", "t2"


def model(running_fix, ask_fix, old_recorded=True, flaky=True):
    # log: tuple of (run, pid_started recorded, status, ender)
    # state: (occupant of P, log, ask pc, ask seen start, ask chosen, sweep pc, sweep obs, child pc)
    init_log = (("R_old", T1 if old_recorded else None, "running", None),)
    init = (T1, init_log, "idle", None, None, "idle", (), "none")
    true_start = {"R_old": T1, "R_new": T2}

    def setrun(log, run, status, ender):
        return tuple((r, ps, status, ender) if r == run else (r, ps, st, e) for r, ps, st, e in log)

    def unfinished(log):
        return [(r, ps) for r, ps, st, _ in log if st == "running"]

    def actions(s):
        occ, log, apc, aseen, achosen, wpc, wobs, cpc = s
        out = []

        def st(**kw):
            d = dict(occ=occ, log=log, apc=apc, aseen=aseen, achosen=achosen, wpc=wpc, wobs=wobs, cpc=cpc)
            d.update(kw)
            return (d["occ"], d["log"], d["apc"], d["aseen"], d["achosen"], d["wpc"], d["wobs"], d["cpc"])

        # The old agent crashes (P is free).
        if occ == T1:
            out.append(("old agent crashes (no SessionEnd)", st(occ=None)))
        # cpt ask: spawn cpt run, which gets the reused pid P.
        if apc == "idle" and occ is None:
            out.append(("ask: spawn cpt run, pid P reused (start t2)", st(occ=T2, apc="spawned", cpc="planning")))
        if apc == "spawned":
            if ask_fix:
                out.append(("ask: started(P) = t2", st(apc="opened", aseen=T2)))
                if flaky:
                    out.append(("ask: started(P) fails (None)", st(apc="opened", aseen=None)))
            else:
                out.append(("ask: opened", st(apc="opened")))
        # The child: records its launch, or fails before that.
        if cpc == "planning":
            out.append(("cpt run: append start R_new (pid P, t2)", st(log=log + (("R_new", T2, "running", None),), cpc="agent")))
            out.append(("cpt run: refused before its start (budget, gate)", st(occ=None, cpc="gone")))
        if cpc == "agent":
            out.append(("agent exits (killed by ask's close)", st(occ=None, cpc="gone")))
        # ask close: once the child is gone, find the launch and record its end.
        if apc == "opened" and cpc == "gone":
            cands = [r for r, ps, stt, _ in log if stt == "running"]  # pid P for every run here
            if ask_fix:
                cands = [r for r, ps, stt, _ in log if stt == "running" and aseen is not None and ps is not None and ps == aseen]
            chosen = cands[-1] if cands else None  # runs().rev().find(...)
            label = f"ask: its launch is {chosen}" if chosen else "ask: no launch of its own found"
            out.append((label, st(apc="closing", achosen=chosen)))
        if apc == "closing":
            if achosen:
                out.append((f"ask: append end of {achosen}", st(log=setrun(log, achosen, "ended", "ask"), apc="done")))
            else:
                out.append(("ask: nothing to end", st(apc="done")))
        # The sweep: one pass over the unfinished runs.
        if wpc == "idle" and unfinished(log):
            out.append(("sweep: read unfinished runs", st(wpc=("todo", tuple(r for r, _ in unfinished(log))), wobs=())))
        if isinstance(wpc, tuple) and wpc[0] == "todo":
            todo = wpc[1]
            if not todo:
                out.append(("sweep: done", st(wpc="done")))
            else:
                run = todo[0]
                rec = next(ps for r, ps, _, _ in log if r == run)
                if wobs == ():
                    out.append((f"sweep {run}: alive(P) = {occ is not None}", st(wobs=(occ is not None,))))
                elif len(wobs) == 1:
                    out.append((f"sweep {run}: started(P) = {occ}", st(wobs=wobs + (occ,))))
                    if flaky and occ is not None:
                        out.append((f"sweep {run}: started(P) fails (None)", st(wobs=wobs + ("fail",))))
                else:
                    alive, seen = wobs
                    seen_val = None if seen == "fail" else seen
                    if running_fix:
                        # The code cannot tell a failed `ps` from a process that ended
                        # between the two calls: both are None, and both count as running.
                        running = alive and (rec is None or seen_val is None or seen_val == rec)
                    else:
                        running = alive and (rec is None or seen_val == rec)
                    status = next(stt for r, _, stt, _ in log if r == run)
                    nxt = st(wpc=("todo", todo[1:]), wobs=())
                    if not running and status == "running":
                        n = list(nxt)
                        n[1] = setrun(log, run, "aborted", "sweep")
                        out.append((f"sweep {run}: not running, append aborted", tuple(n)))
                    else:
                        out.append((f"sweep {run}: running, left", nxt))
        return out

    def invariant(s):
        occ, log, *_ = s
        for r, ps, stt, ender in log:
            if stt == "aborted" and occ == true_start[r]:
                return f"{r} recorded aborted while its process runs"
            if ender == "ask" and r != "R_new":
                return f"cpt ask recorded the end of {r}, not of its own launch"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("S2 run bookkeeping with a reused pid and a failing observation")
    ok &= not report("running(): started() unknown read as gone (expect a counterexample)", check(*model(running_fix=False, ask_fix=True)))
    ok &= not report("ask matches its launch by pid only (expect a counterexample)", check(*model(running_fix=True, ask_fix=False)))
    ok &= report("with the fixes", check(*model(running_fix=True, ask_fix=True)))
    ok &= report("with the fixes, R_old's start time never recorded", check(*model(running_fix=True, ask_fix=True, old_recorded=False)))
    sys.exit(0 if ok else 1)
