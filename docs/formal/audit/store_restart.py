"""Durable operation receipts and ordered audit publication after a process stops.

Code: src/store/delivery.rs record_with; src/store/sqlite/delivery.rs deliver; src/audit.rs append_unless
Property: with a stable operator operation_id and retained audit history, each committed request changes data once, delivers in order once and cannot acknowledge an absent event.
Result: two concurrent requests for one tree and a foreign row, with arbitrary repeated restarts. Atomic database commit and eventual successful flush are assumed.
"""
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify, counterexample


class State(NamedTuple):
    writes: tuple = ()
    pending: tuple = ()
    attempted: bool = False
    audit: tuple = ()
    ack: bool = False


def run(omit=None):
    def steps(s):
        # Both callers can pass the initial pending check before either commits.
        for request in (1, 2):
            if request not in s.writes or omit == "receipt":
                yield "commit", s._replace(writes=s.writes+(request,), pending=s.pending+(request,))
        if omit == "tree":
            yield "foreign", s._replace(audit=s.audit+(3,))
        if not s.pending:
            return
        first, *rest = s.pending
        if s.ack:
            yield "restart", s._replace(ack=False)
        if not s.attempted:
            yield "mark", s._replace(attempted=True)
        elif not s.ack:
            row = () if first in s.audit and omit != "dedup" else (first,)
            yield "publish", s._replace(audit=s.audit+row, ack=True)
        if s.ack or omit == "ack":
            yield "delete", s._replace(pending=tuple(rest), attempted=False, ack=False)

    def invariant(s):
        if len(set(s.writes)) != len(s.writes):
            return "duplicate mutation"
        if 3 in s.audit:
            return "foreign delivery"
        if s.audit != s.writes[:len(s.audit)]:
            return "duplicate or reordered"
        if len(s.pending)+len(s.audit) < len(s.writes):
            return "lost event"

    return verify(State(), steps, invariant, lambda s: not s.pending,
                  lambda s, e: e in ("mark", "publish", "delete"))


if __name__ == "__main__":
    print(run()[:3])
    for key, why in (("receipt", "duplicate mutation"), ("tree", "foreign delivery"),
                     ("dedup", "duplicate or reordered"), ("ack", "lost event")):
        counterexample(run, key, why)
