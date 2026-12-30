"""One issuance, one Console call, revocation, crash and cleanup.

Code: src/console.rs grant, held, list, revoke; src/main.rs session_evidence_for
Property: no token before audit, a record removed before lookup cannot authorize a new call, agent and ambiguous session observations block admission. Orphan files are removable on expiry.
Result: all interleavings. The record read and subsequent checks are separate. A call that read the record before revocation may finish. Recovery assumes an advancing clock, readable ordinary files and eventual successful cleanup.
"""
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify, counterexample


class State(NamedTuple):
    issuer: str = "start"
    file: bool = False
    audited: bool = False
    token: bool = False
    expired: bool = False
    process: str = "same"
    session: str = "outside"
    call: str = "idle"
    invalid: bool = False


def run(omit=None):
    def steps(s):
        if s.issuer == "start":
            yield "create", s._replace(issuer="created", file=True)
            yield "create_error", s._replace(issuer="done")
        if s.issuer == "created":
            yield "audit", s._replace(issuer="logged", audited=True)
            yield "audit_error", s._replace(issuer="rollback", token=omit == "audit")
        if s.issuer == "rollback":
            yield "remove", s._replace(file=False, issuer="done")
            yield "cleanup_error", s._replace(issuer="done")
        if s.issuer == "logged":
            yield "return", s._replace(token=True, issuer="done")
        if s.issuer != "done":
            yield "crash", s._replace(issuer="done")
        if s.file:
            yield "revoke", s._replace(file=False)
            if not s.expired:
                yield "expire", s._replace(expired=True)
            elif omit != "sweep":
                yield "sweep", s._replace(file=False)
        if s.process == "same":
            for p in ("gone", "reused", "unknown"):
                yield p, s._replace(process=p)
        if s.session == "outside":
            for phase in ("running", "damaged"):
                yield phase, s._replace(session=phase)
        if s.session == "running":
            yield "hook", s._replace(session="reported")
        if s.session in ("running", "reported"):
            yield "exit", s._replace(session="exited")
        if s.token and s.call == "idle":
            yield "request", s._replace(call="lookup")
        if s.call == "lookup":
            yield "read", s._replace(call="checking" if s.file else "missing")
        if s.call in ("checking", "missing"):
            guards = dict(present=s.call == "checking", time=not s.expired, pid=s.process == "same",
                          session=s.session in ("outside", "exited"))
            ok = all(v for k, v in guards.items() if k != omit)
            yield "admission", s._replace(call="running" if ok else "done",
                                           invalid=ok and not all(guards.values()))
        if s.call == "running":
            yield "finish", s._replace(call="done")

    def invariant(s):
        if s.token and not s.audited:
            return "unaudited token"
        if s.invalid:
            return "invalid admission"

    return verify(State(), steps, invariant,
                  lambda s: s.issuer == "done" and not s.file and s.call in ("idle", "done"),
                  lambda s, e: e in ("create", "audit", "remove", "return", "expire",
                                     "sweep", "read", "admission", "finish"))


if __name__ == "__main__":
    print(run()[:3])
    for guard in ("present", "time", "pid", "session"):
        counterexample(run, guard, "invalid admission")
    counterexample(run, "audit", "unaudited token")
    counterexample(run, "sweep", "recovery stalled")
