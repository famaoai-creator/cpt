"""E3: a Work takes only its allowed transitions, whoever writes at once (src/work.rs: deliver,
evidence, verdict, retract, lock_acceptance; src/handoff.rs settle; src/mcp.rs work tools).

The Work's status is the fold of its log rows (work::load_at). Allowed:
  open      --deliver-->            delivered
  delivered --verdict accept-->     accepted   (copies its artifacts into out/)
  delivered --verdict reject-->     rejected
  delivered --verdict rework-->     open
  accepted  --retract-->            delivered  (takes them out of out/ again)
Actors, all on one Work that starts open:
  D1, D2  deliver (an agent's session through MCP, and cpt after the agent's turn):
          get (read the log) -> status open? -> append "deliver"
  V1      the person's verdict (accept), V2 a rule's (rework); RT a retract after accept.
          verdict and retract read and append under lock_acceptance (one locked step).
`old=True`: deliver (and evidence) read and append without the lock: two steps.
The fixed code takes lock_acceptance in deliver and evidence too: one locked step.

Invariants:
  W1 every appended row is allowed from the status the log had just before it
  W2 a Work whose results are in out/ (accepted) reads as accepted
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

NEXT = {
    ("open", "deliver"): "delivered",
    ("delivered", "accept"): "accepted",
    ("delivered", "reject"): "rejected",
    ("delivered", "rework"): "open",
    ("accepted", "retract"): "delivered",
}
DELIVERERS = ("D1", "D2")
LOCKED = (("V1", "accept", "delivered"), ("V2", "rework", "delivered"), ("RT", "retract", "accepted"))


def fold(rows):
    st = "open"
    for r in rows:
        st = NEXT.get((st, r), {"deliver": "delivered", "accept": "accepted", "reject": "rejected", "rework": "open", "retract": "delivered"}[r])
    return st


def model(old=False, only_w2=False):
    # state: (rows, in_out(bool), d_pcs, done_locked(frozenset), bad)
    init = ((), False, ("get", "get"), frozenset(), "")

    def actions(s):
        rows, in_out, dpcs, done, bad = s
        if (bad and not only_w2) or len(rows) > 5:
            return []
        out = []
        st = fold(rows)

        def append(r, rows=rows, in_out=in_out):
            why = "" if (st, r) in NEXT else f"W1: '{r}' appended while the Work is {st}"
            return rows + (r,), why

        for k, d in enumerate(DELIVERERS):
            pc = dpcs[k]

            def go(new_pc, *, rows=rows, bad=bad, label):
                d2 = dpcs[:k] + (new_pc,) + dpcs[k + 1:]
                out.append((f"{d}: {label}", (rows, in_out, d2, done, bad)))

            if pc == "get":
                if st != "open":
                    go("done", label=f"get: {st}, not open")
                elif old:
                    go("append", label="get: open (no lock)")
                else:
                    r2, why = append("deliver")
                    go("done", rows=r2, bad=why, label="under the lock: open -> append deliver")
            elif pc == "append":
                r2, why = append("deliver")
                go("done", rows=r2, bad=why, label="append deliver")
        for name, verdict, need in LOCKED:
            if name in done or st != need:
                continue
            r2, why = append(verdict)
            io = True if verdict == "accept" else (False if verdict == "retract" else in_out)
            out.append((f"{name}: under the lock: {need} -> {verdict}", (r2, io, dpcs, done | {name}, why)))
        return out

    def invariant(s):
        rows, in_out, _, _, bad = s
        if bad and not only_w2:
            return bad
        if in_out and fold(rows) != "accepted":
            return f"W2: its results are in out/ but it reads as {fold(rows)}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E3 a Work's transitions with deliveries and verdicts at once")
    ok &= not report("before the fix (expect: a second deliver on a delivered Work)", check(*model(old=True)))
    ok &= not report("before the fix, W2 alone (expect: an accepted Work reads as delivered)", check(*model(old=True, only_w2=True)))
    ok &= report("as fixed: W1, W2", check(*model()))
    sys.exit(0 if ok else 1)
