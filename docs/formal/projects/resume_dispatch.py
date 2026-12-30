"""Concurrent dispatch, hold, carries, expiry, partial OpenWork retry, lease, and retry safety for cpt-resume.

Code: projects/resume/src/store.rs `claim_for_dispatch`, `reset_for_retry`;
  projects/resume/src/engine.rs `tick_compartment`, `evaluate_trigger`, `execute_action`, `retry_wait`
Property: at most one continuation dispatches per wait; held, carried, or expired waits never dispatch;
  retry resets only after the lease expires and no audit session is running;
  retrying a partially failed OpenWork reuses the already-opened Work instead of opening a second one
Result: two workers, with holds allowed between observation and the final
  pre-claim check. The check and claim are one model step. Later holds do
  not interrupt a dispatch. Dropping a guard yields a counterexample.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def check_guards():
    # State: (status, held, carries, expired, lease_live, audit_running, dispatched, opened, w1, w2, bad_retry)
    # w1, w2 phases: idle -> observed -> claimed -> done
    init = ("waiting", False, False, False, False, False, 0, 0, "idle", "idle", False)

    def make(
        claim_tx=True,
        check_lease=True,
        recheck_hold=True,
        check_carries=True,
        check_audit=True,
        check_expiry=True,
        reuse_opened=True,
    ):
        def actions(s):
            status, held, carries, expired, lease, audit, disp, opened, w1, w2, bad_retry = s
            acts = []
            if status == "waiting" and not held:
                acts.append(("hold on", (status, True, carries, expired, lease, audit, disp, opened, w1, w2, bad_retry)))
            if status == "waiting" and w1 == "idle" and w2 == "idle":
                if not carries:
                    acts.append(("mark carries", (status, held, True, expired, lease, audit, disp, opened, w1, w2, bad_retry)))
                if not expired:
                    acts.append(("wait expires", (status, held, carries, True, lease, audit, disp, opened, w1, w2, bad_retry)))

            # Step 1: workers observe waiting and check hold, expiry, and carries.
            for idx, ws in ((1, w1), (2, w2)):
                other = w2 if idx == 1 else w1
                if ws != "idle" or status != "waiting":
                    continue
                if held:
                    continue
                if check_expiry and expired:
                    acts.append((f"w{idx} cancels expired", ("cancelled", held, carries, expired, lease, audit, disp, opened, w1, w2, bad_retry)))
                    continue
                if check_carries and carries:
                    acts.append((f"w{idx} blocks carries", ("blocked", held, carries, expired, lease, audit, disp, opened, w1, w2, bad_retry)))
                    continue
                nw1 = "observed" if idx == 1 else other
                nw2 = "observed" if idx == 2 else other
                acts.append((f"w{idx} observes waiting", (status, held, carries, expired, lease, audit, disp, opened, nw1, nw2, bad_retry)))

            # Step 2: workers claim. With atomic claim_tx, only status=='waiting' succeeds.
            for idx, ws in ((1, w1), (2, w2)):
                other = w2 if idx == 1 else w1
                if ws != "observed":
                    continue
                if recheck_hold and held:
                    continue
                if claim_tx and status != "waiting":
                    continue
                nw1 = "claimed" if idx == 1 else other
                nw2 = "claimed" if idx == 2 else other
                acts.append((f"w{idx} claims", ("dispatching", held, carries, expired, True, False, disp, opened, nw1, nw2, bad_retry)))

            # Step 3: claimed workers complete, partially fail OpenWork, or crash leaving lease + audit session.
            for idx, ws in ((1, w1), (2, w2)):
                other = w2 if idx == 1 else w1
                if ws != "claimed":
                    continue
                nw1 = "done" if idx == 1 else other
                nw2 = "done" if idx == 2 else other
                next_opened = opened if (reuse_opened and opened > 0) else opened + 1
                acts.append((f"w{idx} dispatches", ("done", held, carries, expired, True, True, disp + 1, next_opened, nw1, nw2, bad_retry)))
                nw1c = "idle" if idx == 1 else other
                nw2c = "idle" if idx == 2 else other
                # Partial OpenWork failure: work was opened once, ask failed; lease dropped, audit ended.
                if opened == 0:
                    acts.append((f"w{idx} partial open_work failure", ("failed", held, carries, expired, False, False, disp, 1, nw1c, nw2c, bad_retry)))
                acts.append((f"w{idx} crashes", ("dispatching", held, carries, expired, True, True, disp, opened, nw1c, nw2c, bad_retry)))

            if status == "dispatching" and (lease or audit):
                if lease:
                    acts.append(("lease expires", (status, held, carries, expired, False, audit, disp, opened, w1, w2, bad_retry)))
                if audit:
                    acts.append(("audit ends", (status, held, carries, expired, lease, False, disp, opened, w1, w2, bad_retry)))

            if status in ("dispatching", "failed"):
                lease_ok = (not check_lease) or (not lease)
                audit_ok = (not check_audit) or (not audit)
                if lease_ok and audit_ok:
                    br = bad_retry or lease or audit
                    acts.append(("operator retry", ("waiting", held, carries, expired, lease, audit, disp, opened, "idle", "idle", br)))
            return acts

        def invariant(s):
            status, held, carries, expired, lease, audit, disp, opened, w1, w2, bad_retry = s
            if disp > 1:
                return f"dispatched {disp} times"
            if disp > 0 and held:
                return "dispatched while held"
            if disp > 0 and carries:
                return "dispatched carried question"
            if disp > 0 and expired:
                return "dispatched expired wait"
            if opened > 1:
                return f"opened {opened} works for one wait"
            if bad_retry:
                return "retried while lease live or audit session running"
            return None

        return init, actions, invariant

    ok = True
    print("resume_dispatch: cpt-resume claim, hold, carries, expiry, partial OpenWork, lease, and retry safety")
    ok &= report("all guards active", check(*make()))
    ok &= not report("without atomic claim tx (expect counterexample)", check(*make(claim_tx=False)))
    ok &= not report("without lease check on retry (expect counterexample)", check(*make(check_lease=False)))
    ok &= not report("without final hold check (expect counterexample)", check(*make(recheck_hold=False)))
    ok &= not report("without carries check (expect counterexample)", check(*make(check_carries=False)))
    ok &= not report("without expiry check (expect counterexample)", check(*make(check_expiry=False)))
    ok &= not report("without audit check on retry (expect counterexample)", check(*make(check_audit=False)))
    ok &= not report("without reusing opened_work on retry (expect counterexample)", check(*make(reuse_opened=False)))
    return ok


if __name__ == "__main__":
    sys.exit(0 if check_guards() else 1)
