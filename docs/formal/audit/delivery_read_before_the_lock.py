"""A delivery's line looked for before the log's lock, then only in what was appended since.

Code: src/audit.rs `append_unless`; src/audit/stream.rs `scan_events_after`; src/store/delivery.rs `recorded`
Property: a delivery tried again, by any number of processes at once, is in the log once (D1); a delivery nobody has appended is appended by the one that tries (D2)
Result: holds in all reachable states. Appending on what was read before the lock alone puts a delivery in the log twice (the known-bad variant)

`append_unless` appends a delivery's line unless the log already holds it. It read the
whole log for the line while holding the log's lock, which every hook's append waits for.
Now, one step per reading:
  read     read the log as far as it goes, without the lock: found or not, and where it ended
  lock     take the log's lock
  rest     read only the lines after where `read` ended: found or not
  append   append the line, unless either reading found it
  unlock
A line once whole never changes, and under the lock nobody else appends, so `read` and
`rest` together are the log as it is at `append`.

Processes: two that try the same delivery (a retry after a lost acknowledgement, in two
processes), and a hook that appends other lines at any time under the lock.

Not modelled: the chain. `rest` goes on only when the line before it still has the hash
`read` saw (`scan_events_after`); when it does not (the log is another, or `read` met a seal
halfway), the code reads the whole log under the lock, which is the step it had before.
Sealing moves lines to another file and changes no line or its number.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

STEPS = ("read", "lock", "rest", "append", "unlock")
OTHER_LINES = 2


def model(read_rest=True):
    procs = ("P", "Q")
    # state: (log: tuple of "x" (the delivery) / "o", lock holder, each: (step, read to, found), other lines left)
    init = ((), None, ((0, 0, False),) * len(procs), OTHER_LINES)

    def actions(st):
        log, lock, ps, others = st
        out = []
        if others and lock is None:
            out.append(("a hook appends a line (lock, append, unlock)", (log + ("o",), lock, ps, others - 1)))
        for k, p in enumerate(procs):
            i, upto, found = ps[k]
            if i >= len(STEPS):
                continue
            step = STEPS[i]

            def go(label, log=log, lock=lock, upto=upto, found=found):
                out.append((f"{p}: {label}", (log, lock, ps[:k] + ((i + 1, upto, found),) + ps[k + 1:], others)))

            if step == "read":
                go(f"read the log without the lock ({len(log)} lines)", upto=len(log), found="x" in log)
            elif step == "lock":
                if lock is None:
                    go("lock", lock=p)
            elif step == "rest":
                if read_rest:
                    go(f"read the lines after {upto}", found=found or "x" in log[upto:])
                else:
                    go("(the lines appended since are not read)")
            elif step == "append":
                if found:
                    go("found: nothing appended")
                else:
                    go("append the delivery", log=log + ("x",))
            elif step == "unlock":
                go("unlock", lock=None)
        return out

    def invariant(st):
        log, lock, ps, others = st
        if log.count("x") > 1:
            return "D1: the delivery is in the log twice"
        if all(i >= len(STEPS) for i, _, _ in ps) and "x" not in log:
            return "D2: the delivery was never appended"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("audit: a delivery's line looked for before the lock")
    ok &= not report("append on what was read before the lock (expect the delivery twice)", check(*model(False)))
    ok &= report("as written: the lines appended since are read under the lock", check(*model()))
    sys.exit(0 if ok else 1)
