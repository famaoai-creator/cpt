"""Disclosure and commit points of local AI dispatch.

Code: projects/local-ai/src/main.rs (select, capabilities), projects/local-ai/src/stream.rs (exchange, Progress.check)
Property: No payload reaches a remote or unavailable provider, even on failure.
  At most one local provider sees it. A terminal frame can be published only
  after successful input completion, terminal validation and clean worker exit.
  A caption must be finalized before a listening session succeeds.
Result: Holds for two ordered providers. Accepting remote declarations, retrying
  after dispatch, or publishing a terminal before exit each admits a counterexample.
  This assumes truthful capabilities from a trusted local executable.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from explore import check, report  # noqa: E402


def model(allow_remote=False, replay=False, early=False):
    def actions(state):
        stage, count, remote, sent, terminal, published = state
        if stage in ("probe1", "probe2"):
            if stage == "probe1":
                yield "probe unavailable", ("probe2", count, remote, False, False, False)
            for external in (False, True):
                if not external or allow_remote:
                    yield "select and send", ("live", count + 1, external, False, False, False)
        if stage == "live":
            if not sent:
                yield "input EOF", ("live", count, remote, True, terminal, published)
            if not terminal:
                yield "terminal frame", ("live", count, remote, sent, True, early)
            if terminal and sent:
                yield "clean exit", ("success", count, remote, True, True, True)
            yield "abort", ("failure", count, remote, sent, terminal, published)
            if replay and count == 1:
                yield "try other after failure", ("probe2", count, remote, False, False, False)

    def invariant(state):
        stage, count, remote, sent, terminal, published = state
        if count > 1 or remote:
            return "payload crossed provider boundary"
        if published and not (sent and terminal and stage == "success"):
            return "premature terminal"

    return check(("probe1", 0, False, False, False, False), actions, invariant)


def captions(allow_unfinished=False):
    def actions(state):
        pending, ended = state
        if not ended:
            yield "partial", (True, False)
            yield "final", (False, False)
            if not pending or allow_unfinished:
                yield "end", (pending, True)

    def invariant(state):
        pending, ended = state
        if pending and ended:
            return "unfinished caption at end"

    return check((False, False), actions, invariant)


if __name__ == "__main__":
    assert report("local stream", model())
    assert report("caption completion", captions())
    assert captions(allow_unfinished=True)[1]
    assert model(allow_remote=True)[1] and model(replay=True)[1] and model(early=True)[1]
