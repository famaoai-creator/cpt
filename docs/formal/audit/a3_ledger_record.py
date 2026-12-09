"""A3: two people record on the same case at once (src/ledger.rs record).

record, one step per system call / locked section:
  lock     lock(.cpt/ledger.lock)                          (flock; waits)
  read     index::load + ledger lines of the case          (reads the log to its end)
  append   audit::append of the row, its id E-<lines+1> and, for a raise, I-<issues+1>
           (the log's own lock is inside: one atomic step here, see A1)
  unlock   the ledger lock drops when record returns
Both raise an issue; then each decides on "its" issue (I-0001), so the second event also
checks that the issue exists.

Invariants: event ids E-.... are distinct within the case; issue ids are distinct;
every decision names an issue raised before it in the log.
Known-bad variant: `nolock` (record without the ledger's lock).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PROCS = ("P1", "P2")
PLAN = (("raise", None), ("decide", "I-0001"))


def model(nolock=False):
    # state: (lock, log(tuple of (kind, id, issue)), pcs, step index, seen)
    init = (None, (), tuple("lock" for _ in PROCS), tuple(0 for _ in PROCS), tuple(() for _ in PROCS))

    def actions(st):
        lock, log, pcs, idx, seen = st
        out = []
        for k, p in enumerate(PROCS):
            pc, i = pcs[k], idx[k]
            if i >= len(PLAN):
                continue

            def go(npc, ni=i, nseen=seen[k], *, lock=lock, log=log, label):
                out.append((f"{p}: {label}", (lock, log, pcs[:k] + (npc,) + pcs[k + 1:], idx[:k] + (ni,) + idx[k + 1:], seen[:k] + (nseen,) + seen[k + 1:])))

            kind, issue = PLAN[i]
            if pc == "lock":
                if nolock:
                    go("read", label="no lock")
                elif lock is None:
                    go("read", lock=p, label="lock ledger.lock")
            elif pc == "read":
                go("append", nseen=log, label=f"read the case ({len(log)} events)")
            elif pc == "append":
                issues = [e[2] for e in seen[k] if e[0] == "raise"]
                if kind == "decide" and issue not in issues:
                    go("unlock", label=f"refuse: no issue {issue}")
                else:
                    iss = issue or f"I-{len(issues) + 1:04}"
                    row = (kind, f"E-{len(seen[k]) + 1:04}", iss)
                    go("unlock", log=log + (row,), label=f"append {row}")
            elif pc == "unlock":
                go("lock", i + 1, (), lock=None if lock == p else lock, label="unlock")
        return out

    def invariant(st):
        log = st[1]
        ids = [e[1] for e in log]
        if len(set(ids)) != len(ids):
            return f"two events with one id: {ids}"
        raised = [e[2] for e in log if e[0] == "raise"]
        if len(set(raised)) != len(raised):
            return f"two issues with one id: {raised}"
        for n, e in enumerate(log):
            if e[0] == "decide" and e[2] not in [x[2] for x in log[:n] if x[0] == "raise"]:
                return f"a decision on {e[2]} before it was raised"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A3 ledger: two people record on one case")
    ok &= not report("without the ledger lock (expect duplicate ids)", check(*model(nolock=True)))
    ok &= report("as merged", check(*model()))
    sys.exit(0 if ok else 1)
