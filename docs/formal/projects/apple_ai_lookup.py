"""Single read-only note lookup per question, even when two tool invocations race.

Code: projects/local-ai/swift/LookupAttempt.swift (reserve, record), adapters/apple-intelligence/Notes.swift (call, lookup)
Property: At most one ranking starts per question. Failed attempts keep the
  reservation and cannot authorize an answer. Only a committed lookup can.
Result: All interleavings satisfy both properties. Reserving only at publication
  lets two invocations compute. Returning on reservation alone allows a false answer.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from explore import check, report  # noqa: E402


def model(reserve_first=True, require_result=True):
    def actions(state):
        attempts, phase, answered = state
        if answered:
            return
        if attempts < 2 and (phase == "new" or not reserve_first):
            yield "reserve before ranking", (attempts + 1, "ranking", False)
        if phase == "ranking":
            yield "failed without retry", (attempts, "failed", False)
            yield "publish IDs", (attempts, "complete", False)
        if phase == "complete" or (not require_result and phase != "new"):
            yield "accept answer", (attempts, phase, True)

    def invariant(state):
        attempts, phase, answered = state
        if attempts > 1 or (answered and phase != "complete"):
            return "invalid retrieval"

    return check((0, "new", False), actions, invariant)


if __name__ == "__main__":
    assert report("one retrieval", model())
    assert model(reserve_first=False)[1] and model(require_result=False)[1]
