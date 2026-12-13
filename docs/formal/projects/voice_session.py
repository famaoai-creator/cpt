"""Live Voice session cleanup and bounded backlog.

Code: projects/voice/src/stream.rs run, ExternalPermit and History, projects/voice/src/cascade_live.rs enqueue
Property: every completed external session attempts end-io, publishing requires successful final validation and cleanup, and telemetry rollover or overlapping speech alone cannot abort the session
Result: the bounded model holds. Skipping cleanup on errors, aborting on a full queue or history, and publishing on failed cleanup all produce counterexamples

An invocation has already opened. The scheduler can interleave a monitor failure,
a failing or successful worker, completed turns and new speech. Two units stand
for the pending audio budget and two rows for retained history. An additional
utterance beyond the budget replaces the older one. A final successful check
is a point-in-time result. A cleanup attempt can itself fail. Process death,
transport timing, audio content and permission changes after the final check
are outside the model.
"""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check, report  # noqa: E402


def session(fault=None):
    # phase, pending units, recent rows, final check, cleanup outcome
    initial = ("start", 0, 0, False, None)

    def actions(state):
        phase, pending, rows, valid, end = state
        choices = []

        def step(name, target, queue=pending, kept=rows, checked=valid, cleanup=end):
            choices.append((name, (target, queue, kept, checked, cleanup)))

        if phase in ("start", "running", "validate"):
            step("monitor failed or permission revoked", "cleanup")
            step("worker or final check failed", "failed" if fault == "early" else "cleanup")
        if phase == "start":
            step("worker ready", "running")
        if phase == "running":
            step("speech arrived", "overflow" if pending == 2 and fault == "queue" else "running",
                 queue=pending + 1 if pending < 2 else 1)
            if pending:
                step("process pending audio", "overflow" if rows == 2 and fault == "history" else "running",
                     queue=0, kept=min(2, rows + 1))
            else:
                step("worker completed", "validate")
        if phase == "validate":
            step("final check passed", "cleanup", checked=True)
        if phase == "cleanup":
            step("end-io succeeded", "publish" if valid else "failed", cleanup=True)
            step("end-io failed", "publish" if valid and fault == "publish" else "failed", cleanup=False)
        return choices

    def invariant(state):
        phase, pending, rows, valid, end = state
        if phase == "overflow" or pending > 2 or rows > 2:
            return "bounded load stopped the session or exceeded its budget"
        if phase in ("publish", "failed") and end is None:
            return "returned without attempting end-io"
        if phase == "publish" and not (valid and end):
            return "published without validation and cleanup"
        return None

    return initial, actions, invariant


if __name__ == "__main__":
    ok = report("voice session", check(*session()))
    for variant in ("early", "queue", "history", "publish"):
        ok &= not report(f"known bad {variant} (expect a counterexample)", check(*session(variant)))
    sys.exit(0 if ok else 1)
