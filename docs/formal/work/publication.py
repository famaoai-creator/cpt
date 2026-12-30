"""Visibility of a batch across verdict and withdrawal interruptions.

Code: src/work/publication.rs verdict, ready, recover, src/life.rs share_as
Property: readers never use provisional or withdrawing outputs. Recovery
    preserves a reused path and never rolls back a committed verdict.
Result: two new files plus one reused path, one writer under the label lock,
    readers at each boundary, arbitrary restarts and eventual retry without
    further faults. External filesystem mutation and power loss are excluded.
"""
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify, counterexample


class State(NamedTuple):
    pending: str = ""
    accepted: bool = False
    files: int = 4
    crashed: bool = False
    done: bool = False


def publication(omit=None):
    def steps(s):
        if s.pending and not s.crashed:
            yield "crash", s._replace(crashed=True)
        if s.done:
            return
        if not s.pending:
            yield "begin", s._replace(pending="withdraw" if s.accepted else "accept")
        elif s.pending == "accept":
            if s.crashed and (not s.accepted or omit == "commit"):
                yield "rollback", State(files=0 if omit == "reuse" else 4, accepted=s.accepted)
            elif s.accepted:
                yield "clear", s._replace(pending="", crashed=False)
            elif s.files == 7:
                yield "verdict", s._replace(accepted=True)
            else:
                yield "publish", s._replace(files=s.files | (2 if s.files & 1 else 1))
        elif not s.accepted:
            yield "clear", s._replace(pending="", done=True)
        elif s.files:
            yield "archive", s._replace(files=s.files & (s.files - 1), crashed=False)
        else:
            yield "retract", s._replace(accepted=False)

    def invariant(s):
        ready = not s.pending or s.accepted == (s.pending == "accept")
        if s.pending == "accept" and not s.accepted and s.files & 3 and (ready or omit == "share"):
            return "provisional share"
        if s.pending == "withdraw" and s.accepted and s.files and (ready or omit == "proof"):
            return "withdrawn proof"
        if s.accepted and ready and s.files != 7:
            return "lost commit"
        if not s.pending and not s.accepted and not s.done and s.files != 4:
            return "lost reuse"

    return verify(State(), steps, invariant, lambda s: s.done, lambda s, e: e != "crash")


if __name__ == "__main__":
    print(publication()[:3])
    for key, why in [("share", "provisional share"), ("proof", "withdrawn proof"),
                     ("commit", "lost commit"), ("reuse", "lost reuse")]:
        counterexample(publication, key, why)
