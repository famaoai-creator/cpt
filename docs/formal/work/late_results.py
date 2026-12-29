"""A slow review or delegate response finishing after its target changed.

Code: src/work.rs review_lock, review_result, review_verdict, src/cli/work.rs review, src/mcp/external/delegate.rs JobState::publish
Property: an old review cannot alter a replacement delivery and a cancelled job never publishes a late result.
Result: all interleavings for one review and one replacement, or one cancellation and one worker. Mutations remove each commit guard.
"""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify, counterexample


def run(domain, omit=None):
    job = domain == "job"

    def steps(s):
        phase, target, bad = s
        if target == "original" and (not job or phase != "done"):
            if job:
                yield "cancel", (phase, "cancelled", bad)
            else:
                yield "rework", (phase, "open", bad)
                yield "accept", (phase, "accepted", bad)
        if target in ("open", "accepted"):
            yield "redeliver" if target == "open" else "retract", (phase, "new", bad)
        if phase == "reading":
            yield "finish", ("pending", target, bad)
        if phase == "pending":
            allowed = (target == "original" or omit == "status" and target != "new"
                       or omit == "version" and target == "new")
            yield "commit", ("done", target, allowed and target != "original")

    return verify(("reading", "original", False), steps,
                  lambda s: "late result" if s[2] else None,
                  lambda s: s[0] == "done", lambda s, e: e in ("finish", "commit"))


if __name__ == "__main__":
    for domain in ("job", "review"):
        print(domain, run(domain)[:3])
        counterexample(lambda m: run(domain, m), "status", "late result")
    counterexample(lambda m: run("review", m), "version", "late result")
