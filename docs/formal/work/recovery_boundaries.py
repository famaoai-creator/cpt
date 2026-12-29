"""Interruption between file, Work, Queue and audit updates.

Code: src/life.rs place, reserve_origin; src/work.rs verdict_current and retract; src/queue.rs answer and sync
Property: a completed acceptance retains every origin, a completed withdrawal removes the results and a failed claimant never duplicates a refreshed decision.
Result: two files and one competing refresh. Recovery assumes unchanged source bytes and retry of the same operation after I/O recovers. Partial files can exist before the verdict. A queue claim alone is not proof of execution.
"""
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify, counterexample


class Work(NamedTuple):
    phase: str = "accept"
    pc: int = 0
    files: int = 0
    origins: int = 0
    tagged: int = 0
    archived: int = 0


def work(omit=None):
    def steps(s):
        # Stop on either side of each persisted operation. The next invocation
        # starts at artifact zero and can encounter newly tagged, identical bytes.
        if s.phase in ("accept", "withdraw") and s.pc:
            yield "restart", s._replace(pc=0)
        if s.phase == "accept":
            if s.pc == 0 and not s.origins:
                yield "tag", s._replace(origins=3)
            if s.pc == 4:
                yield "verdict", s._replace(phase="accepted", pc=0)
            else:
                bit = 1 << (s.pc // 2)
                if s.pc % 2 == 0:
                    skip = omit == "reserve" or (omit == "reuse" and s.files & bit)
                    yield "reserve", s._replace(pc=s.pc+1, tagged=s.tagged | (0 if skip else s.origins & bit))
                else:
                    yield "publish", s._replace(pc=s.pc+1, files=s.files | bit)
            if omit == "early" and s.pc == 2:
                yield "early", s._replace(phase="accepted", pc=0)
        elif s.phase == "accepted":
            yield "withdraw", s._replace(phase="withdraw")
        elif s.phase == "withdraw":
            if s.pc == 4:
                yield "retract", s._replace(phase="retracted")
            else:
                bit = 1 << (s.pc // 2)
                if s.pc % 2 == 0:
                    yield "archive", s._replace(pc=s.pc+1, archived=s.archived | (s.files & bit))
                else:
                    yield "remove", s._replace(pc=s.pc+1, files=s.files & ~bit if omit != "remove" else s.files)

    def invariant(s):
        if s.phase == "accepted" and s.files != 3:
            return "partial acceptance"
        if s.phase == "retracted" and (s.files or s.archived != 3):
            return "partial withdrawal"
        if s.phase == "accepted" and s.origins & ~s.tagged:
            return "lost origin"
        if s.phase != "accept" and s.files | s.archived != 3:
            return "lost copy"

    return verify(Work(), steps, invariant, lambda s: s.phase in ("accepted", "retracted"),
                  lambda s, e: e not in ("restart", "tag"))


def queue(omit=None):
    # Two successive question ids for one delivery. Refresh while a claimant
    # is outside the queue lock can create a replacement, including after death.
    def steps(s):
        first, second, applied = s
        if first == "open":
            yield "claim", ("claimed", second, applied)
        if first == "claimed":
            yield "error", ("open" if second == "none" or omit == "rollback" else "closed", second, applied)
            yield "crash", ("abandoned", second, applied)
            if not applied or omit == "version":
                yield "commit", ("done", second, applied + 1)
            else:
                yield "obsolete", ("closed", second, applied)
        if first in ("claimed", "abandoned") and second == "none" and omit != "refresh":
            yield "refresh", (first, "open", applied)
        if second == "open":
            # Work lock and delivery version are checked at verdict time.
            if not applied or omit == "version":
                yield "replacement", (first, "done", applied + 1)
            else:
                yield "close", (first, "closed", applied)

    def invariant(s):
        if s[:2] == ("open", "open"):
            return "duplicate question"
        if s[2] > 1:
            return "duplicate verdict"

    return verify(("open", "none", 0), steps, invariant,
                  lambda s: s[2] == 1 and "open" not in s and "claimed" not in s, lambda s, e: e not in ("error", "crash"))


if __name__ == "__main__":
    for model, mutants in [(work, {"early": "partial acceptance", "reuse": "lost origin",
                                   "reserve": "lost origin", "remove": "partial withdrawal"}),
                           (queue, {"rollback": "duplicate question", "version": "duplicate verdict",
                                    "refresh": "recovery stalled"})]:
        print(model.__name__, model()[:3])
        for key, reason in mutants.items():
            counterexample(model, key, reason)
