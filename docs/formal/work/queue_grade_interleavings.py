"""Two Console editors with one shared grade file and an optional revocation.

Code: projects/console/src/panels/answer_metrics/checks.rs save_grade
Property: for two initially ungraded snapshots, no accepted edit is lost and only
    one save wins for the same sample. Revocation before the last grant check blocks a write.
Result: holds for all schedules of two editors and a revoker. Omitting the lock,
    revision check or final grant check exposes a counterexample.
"""
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check


class State(NamedTuple):
    pc: tuple = ("start", "start")
    owner: int = -1
    live: bool = True
    file: tuple = (0, 0)
    buffers: tuple = (None, None)
    accepted: int = 0
    unauthorized: bool = False


def put(t, i, v):
    return t[:i] + (v,) + t[i+1:]


def run(same, omit=None):
    def steps(s):
        if s.live:
            yield "revoke", s._replace(live=False)
        for i, stage in enumerate(s.pc):
            slot = 0 if same else i
            if stage == "done":
                continue
            if stage == "start":
                t = s._replace(pc=put(s.pc, i, "lock" if s.live else "done"))
            elif stage == "lock":
                if s.owner != -1:
                    continue
                t = s._replace(pc=put(s.pc, i, "read"), owner=-1 if omit == "lock" else i)
            elif stage == "read":
                if s.file[slot] and omit != "revision":
                    t = s._replace(pc=put(s.pc, i, "done"), owner=-1)
                else:
                    buf = put(s.file, slot, i+1)
                    t = s._replace(pc=put(s.pc, i, "grant"), buffers=put(s.buffers, i, buf))
            elif stage == "grant":
                if s.live or omit == "grant":
                    t = s._replace(pc=put(s.pc, i, "publish"), unauthorized=not s.live)
                else:
                    t = s._replace(pc=put(s.pc, i, "done"), owner=-1)
            else:
                # Revocation after the grant check is not retroactive.
                t = s._replace(pc=put(s.pc, i, "done"), owner=-1, file=s.buffers[i],
                               accepted=s.accepted | (1 << i))
            yield f"{i} {stage}", t

    def invariant(s):
        if s.unauthorized:
            return "expired grant passed the final check"
        if same and s.accepted == 3:
            return "both edits won"
        if any(s.accepted & (1 << i) and i+1 not in s.file for i in range(2)):
            return "accepted edit lost"
        if s.live and s.pc == ("done", "done") and bin(s.accepted).count("1") != (1 if same else 2):
            return "live uncontested save missing"

    return check(State(), steps, invariant)


if __name__ == "__main__":
    for same in (False, True):
        count, failure = run(same)
        assert failure is None, failure
        print("same sample", same, count, "states")
    for same, omit in [(False, "lock"), (True, "revision"), (True, "grant")]:
        _, failure = run(same, omit)
        assert failure, omit
        print("without", omit, failure)
