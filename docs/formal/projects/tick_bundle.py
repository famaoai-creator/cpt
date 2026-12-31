"""The bundled tick (projects/tick): jobs run in the written order, one
failure does not stop the rest, the last-success record never moves
backwards, and freshness says "stopped" only past the bound.

Code: projects/tick/src/main.rs `tick` (sequential, failure-isolated),
  projects/tick/src/lib.rs `JobRecord::record_run` (last_ok_at is a max),
  `freshness` (stale iff never succeeded or age > bound)
Property: within one bundle run, job i+1 starts only after job i ended,
  whatever its outcome; a job's recorded last success is the latest success
  time seen so far; status reports stale exactly when the age of the last
  success exceeds the bound (or there is none).
Result: two overlapping bundle runs over two jobs, each job succeeding or
  failing, the clock advancing between runs. Dropping failure isolation
  (stop the bundle at the first failure) or the max (overwrite last_ok_at
  with any success, even an older-stamped one) yields a counterexample.
  Whether running a job twice is harmless is each job's own model
  (notify_judgment.py, resume_dispatch.py); the bundle adds no path
  around their claims.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

JOBS = ("notify", "resume")
BOUND = 15  # minutes


def make(isolate=True, keep_max=True):
    # State: (clock, records, runners, bad)
    #   clock: minutes, advances in steps
    #   records: per job, last_ok_at minute or None
    #   runners: per bundle run, (next job index, bundle start minute);
    #     a job's success is stamped with its bundle's start, so a bundle
    #     that started earlier can finish a job after a later one did
    #   bad: a property was broken (stopped early / record moved back)
    init = (0, (None, None), ((0, 0), (0, 10)), False)

    def actions(s):
        clock, records, runners, bad = s
        out = []
        if clock < 40:
            out.append(("clock +10m", (clock + 10, records, runners, bad)))
        for r in range(2):
            idx, started = runners[r]
            if idx >= len(JOBS):
                continue
            for ok in (True, False):
                new_records = list(records)
                new_bad = bad
                if ok:
                    was = records[idx]
                    stamped = started
                    new_records[idx] = max(was, stamped) if (keep_max and was is not None) else stamped
                    if was is not None and new_records[idx] < was:
                        new_bad = True
                nxt = idx + 1
                if not ok and not isolate:
                    nxt = len(JOBS)
                    if idx + 1 < len(JOBS):
                        new_bad = True  # a later job never ran in this bundle
                out.append(
                    (
                        f"run{r}: {JOBS[idx]} {'ok' if ok else 'fails'}",
                        (clock, tuple(new_records), runners[:r] + ((nxt, started),) + runners[r + 1 :], new_bad),
                    )
                )
        return out

    def invariant(s):
        clock, records, runners, bad = s
        if bad:
            return "a failure stopped the bundle, or last_ok_at moved backwards"
        # Freshness agrees with the record at every clock.
        for at in records:
            stale = at is None or (clock - at) > BOUND
            if at is not None and clock - at <= BOUND and stale:
                return "fresh success reported stale"
            if at is not None and clock - at > BOUND and not stale:
                return "stopped tick reported fresh"
        return None

    return init, actions, invariant


def main():
    ok = True
    ok &= report("tick bundle: order, isolation, record, freshness", check(*make()))
    ok &= not report("known-bad: first failure stops the bundle", check(*make(isolate=False)))
    ok &= not report("known-bad: last_ok_at overwritten, not maxed", check(*make(keep_max=False)))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
