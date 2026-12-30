"""A delegated Queue answer, interrupted work, human takeover and grading.

Code: src/cli/decide.rs answer_by_rules, src/autonomy/decide.rs record, src/queue.rs attempt and answer, projects/console/src/panels/answer_metrics/checks.rs save_grade
Property: changed authority stops a pending decision at its last check, a started turn cannot be automatically retried, and only one response wins. Old grades do not apply to changed criteria.
Result: finite closure with a single policy change, hold, grade revision and grant loss. Progress requires a human to answer unresolved questions. An already recorded decision is not retroactively cancelled.
"""
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify, counterexample


class State(NamedTuple):
    agent: str = "ready"
    started: bool = False
    answer: str = ""
    policy: bool = True
    held: bool = False
    grant: bool = True
    revision: int = 0
    editor: int = -1
    grade: int = -1
    bad: str = ""


def run(omit=None):
    def steps(s):
        if s.policy:
            yield "change", s._replace(policy=False)
        if not s.held:
            yield "hold", s._replace(held=True)
        if not s.answer:
            if omit != "takeover":
                yield "human", s._replace(answer="human")
            if omit == "loop" and s.agent == "ready":
                yield "retry", s
            if s.agent == "ready" and s.policy and not s.held:
                yield "claim", s._replace(agent="claimed")
            if s.agent == "claimed":
                yield "preflight", s._replace(agent="ready")
                if s.policy and not s.held:
                    yield "launch", s._replace(agent="running", started=True,
                                              bad="second turn" if s.started else "")
            if s.agent in ("claimed", "running", "evaluated", "recorded"):
                yield "crash", s._replace(agent="ready" if omit == "retry" else "stopped")
            if s.agent == "running":
                yield "escalate", s._replace(agent="stopped")
                yield "evaluate", s._replace(agent="evaluated")
            if s.agent == "evaluated":
                if (s.policy or omit == "policy") and (not s.held or omit == "hold"):
                    yield "record", s._replace(agent="recorded",
                                              bad="" if s.policy and not s.held else "lost authority")
                else:
                    yield "defer", s._replace(agent="stopped")
        if s.agent == "recorded" and (not s.answer or omit == "open"):
            yield "answer", s._replace(agent="done", answer="agent",
                                       bad="overwrite" if s.answer else "")
        if s.answer == "agent":
            if s.grant:
                yield "revoke", s._replace(grant=False)
                if s.editor == -1 and s.grade != s.revision:
                    yield "edit", s._replace(editor=s.revision)
            if s.revision == 0:
                yield "revise", s._replace(revision=1)
            if s.editor != -1:
                if (s.grant or omit == "grant") and (s.editor == s.revision or omit == "revision"):
                    yield "save", s._replace(grade=s.editor, editor=-1,
                                              bad="" if s.grant and s.editor == s.revision else "stale grade")
                yield "abort", s._replace(editor=-1)

    return verify(State(), steps, lambda s: s.bad, lambda s: bool(s.answer) and s.editor == -1,
                  lambda s, e: e in ("human", "answer", "abort", "save", "retry"))


if __name__ == "__main__":
    print(run()[:3])
    for mutation, why in (("retry", "second turn"), ("policy", "lost authority"),
                          ("hold", "lost authority"), ("open", "overwrite"),
                          ("grant", "stale grade"), ("revision", "stale grade"),
                          ("loop", "recovery stalled"), ("takeover", "recovery stalled")):
        counterexample(run, mutation, why)
