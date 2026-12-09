"""F8: a cpt-desk thread's turns (projects/desk/src/main.rs, `run_threads`, `sweep`, `apply`).

A thread is a row in the desk's store. Each `say` or `tick` (several processes, one of them
at a time per compartment by the lane, which works as F7's lease; here they may overlap, as
when a lane ran out) runs the thread's turn like this, one store transaction per step:

  claim:  UPDATE ... SET status='running', claim=<mine>, claim_until=now+CLAIM
          WHERE status='queued'                      (expect 1 changed, else skip)
  turn:   the agent's turn (any length; the process may be killed in it)
  finish: UPDATE ... SET status='idle', report=<mine>, claim=NULL
          WHERE status='running' AND claim=<mine>   (else: superseded, nothing kept)
  sweep:  (at the start of every say/tick) running with claim_until < now -> 'interrupted'
  queue:  the coordinator's or the person's `continue`: idle/failed/interrupted -> 'queued'
          (QUEUES times at most here)

Invariants:
  * no turn runs that nobody asked for: turns started <= queues (a cut-off turn is never
    rerun by itself);
  * no two turns of the thread run at once while each is within its claim;
  * the thread's report is always from the turn that held the claim when it finished (a
    superseded turn does not overwrite a later one).

Known-bad variants: claim without the status check, finish without the claim check, and a
sweep that re-queues instead of marking interrupted.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PROCS = ("P1", "P2")
CLAIM = 2
MAX_CLOCK = 5
QUEUES = 2


def model(claim_checks_status=True, finish_checks_claim=True, sweep_requeues=False):
    # thread: (status, claim, claim_until, report); procs: (pc, my claim) per process
    # counters: (queues done, turns started)
    init = (0, ("queued", None, 0, None), tuple(("start", None) for _ in PROCS), (1, 0), 0)

    def actions(s):
        clock, (status, claim, until, rep), procs, (queues, started), serial = s
        out = []
        if clock < MAX_CLOCK:
            out.append(("clock moves on", (clock + 1, (status, claim, until, rep), procs, (queues, started), serial)))
        if status in ("idle", "failed", "interrupted") and queues < QUEUES:
            out.append(("coordinator continues the thread", (clock, ("queued", None, until, rep), procs, (queues + 1, started), serial)))
        for k, p in enumerate(PROCS):
            pc, mine = procs[k]

            def go(new_pc, label, thread=(status, claim, until, rep), mine_k=mine, counters=(queues, started), serial2=serial):
                procs2 = procs[:k] + ((new_pc, mine_k),) + procs[k + 1:]
                out.append((f"{p}: {label}", (clock, thread, procs2, counters, serial2)))

            if pc == "start":
                # sweep, then try to claim
                if status == "running" and until < clock:
                    new = "queued" if sweep_requeues else "interrupted"
                    go("start", f"sweep: running past its claim -> {new}", thread=(new, None, until, rep))
                if status == "queued" or (not claim_checks_status and status != "queued"):
                    token = serial + 1
                    go("turn", f"claims the turn (claim {token}, until {clock + CLAIM})",
                       thread=("running", token, clock + CLAIM, rep), mine_k=token,
                       counters=(queues, started + 1), serial2=token)
                go("done", "nothing queued for it / gives up")
            elif pc == "turn":
                go("finish", "turn done")
                go("killed", "killed in its turn")
            elif pc == "finish":
                if (status == "running" and claim == mine) or not finish_checks_claim:
                    go("done", "records its report", thread=("idle", None, until, mine))
                else:
                    go("done", "superseded: its report is not kept")
        return out

    def invariant(s):
        clock, (status, claim, until, rep), procs, (queues, started), serial = s
        if started > queues:
            return f"{started} turns started, {queues} asked for"
        live = [p for k, p in enumerate(PROCS) if procs[k][0] == "turn" and procs[k][1] == claim and clock <= until]
        if len(live) > 1:
            return f"two turns run at once within their claim: {live}"
        # A report kept from a turn older than the latest claim, once that later turn finished.
        latest_finished = any(procs[k][1] == serial and procs[k][0] in ("finish", "done") for k in range(len(PROCS)))
        if status == "idle" and rep is not None and rep < serial and latest_finished:
            return f"report of claim {rep} kept over the later claim {serial}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F8 cpt-desk thread turns: asked-for turns only, one at a time, the latest report kept")
    ok &= not report("claim without the status check (expect a counterexample)", check(*model(claim_checks_status=False)))
    ok &= not report("finish without the claim check (expect a counterexample)", check(*model(finish_checks_claim=False)))
    ok &= not report("sweep re-queues a cut-off turn (expect a counterexample)", check(*model(sweep_requeues=True)))
    ok &= report("claim, finish and sweep as in cpt-desk", check(*model()))
    sys.exit(0 if ok else 1)
