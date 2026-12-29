"""Browser Bridge status/doctor probes only a complete preflight, one at a time.

Code: projects/browser/src/setup.rs `diagnose_read`, `run_read`, `probe`
Property: I1: no probe starts unless settings, host registration, launcher, extension
files and inbox are all present. I2: two status/doctor processes never probe at once.
I3: acceptance and legacy warnings neither block nor authorize a probe.
Result: holds in all 153 reachable states across all 32 combinations of the five
prerequisites. Variants that probe before the checks, lock after checking, probe without the lock, or treat a
warning as a blocking prerequisite each have a counterexample.

The model has two status/doctor processes and one possible uninstall. The
file lock is non-blocking, as in `files::Locked::take`: a process that finds it held ends
with a busy diagnostic. Challenge tokens, timeout and extension replies are covered by
unit/integration tests, not by this model. Warning rows are deliberately outside the
prerequisite conjunction; the warning-gated variant shows why they must stay outside it.
"""
import itertools
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check  # noqa: E402

MISSING = "done_missing"
BUSY = "done_busy"
WARNING = "done_warning"
PROBED = "done_probed"
TERMINAL = {MISSING, BUSY, WARNING, PROBED}


def put(procs, index, value):
    return tuple(value if i == index else p for i, p in enumerate(procs))


def model(prerequisites, warning=False, gate_warning=False, probe_first=False, use_lock=True, late_lock=False):
    init = (("start", "start"), None, all(prerequisites))

    def actions(state):
        procs, owner, ready = state
        out = []
        if owner is None and ready and use_lock:  # isolate overlapping probes in the no-lock variant
            out.append(("uninstall removes registration", (procs, None, False)))
        for i, proc in enumerate(procs):
            if proc in TERMINAL:
                continue

            def step(action, phase, lock):
                out.append((f"{i}: {action}", (put(procs, i, phase), lock, ready)))

            if proc == "start":
                if use_lock and not late_lock and owner is not None:
                    step("report busy", BUSY, owner)
                elif probe_first:
                    step("probe before the checks", "probing", i)
                elif not ready:
                    step("stop for a missing prerequisite", MISSING, owner)
                elif gate_warning and warning:
                    step("stop for a warning", WARNING, owner)
                else:
                    step("check prerequisites", "checked", i if use_lock and not late_lock else owner)
            elif proc == "checked":
                if use_lock and owner not in (None, i):
                    step("report busy", BUSY, owner)
                else:
                    step("start probe", "probing", i if use_lock else None)
            elif proc == "probing":
                step("finish probing and release the lock", PROBED, None)
        return out

    def invariant(state):
        procs, _, ready = state
        if "probing" in procs and not ready:
            return "I1: a probe started with a missing prerequisite"
        if sum(p == "probing" for p in procs) > 1:
            return "I2: two probes overlap"
        if any(p == WARNING for p in procs):
            return "I3: a warning blocked the probe"
        if any(p == MISSING for p in procs) and ready:
            return "a complete preflight was reported missing"
        return None

    return init, actions, invariant


def expect_counterexample(name, prerequisites=(True,) * 5, **kw):
    seen, bad = check(*model(prerequisites, warning=True, **kw))
    print(f"  {'OK  ' if bad else 'FAIL'} {name}: {'counterexample found: ' + bad[0] if bad else 'no counterexample'}")
    return bad is not None


def main():
    total = 0
    combinations = list(itertools.product((False, True), repeat=5))
    for prerequisites in combinations:
        seen, bad = check(*model(tuple(prerequisites), warning=True))
        total += seen
        if bad:
            why, trace = bad
            print(f"  FAIL browser bridge preflight {prerequisites}: {why}")
            for i, step in enumerate(trace, 1):
                print(f"         {i:2}. {step}")
            return 1
    print(f"  OK   browser bridge preflight: invariant holds in all {total} reachable states across {len(combinations)} prerequisite combinations")

    ok = expect_counterexample("probe before the checks", prerequisites=(False, True, True, True, True), probe_first=True)
    ok &= expect_counterexample("uninstall between checks and lock", late_lock=True)
    ok &= expect_counterexample("probe without the lock", use_lock=False)
    ok &= expect_counterexample("a warning blocks the probe", gate_warning=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
