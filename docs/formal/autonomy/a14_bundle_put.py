"""A14: a worker carrying generations on while an agreement's disposal runs (src/put.rs; src/backup.rs
`pack_held`, `put_holding`, `remove_part`; src/dispose.rs `dispose`).

A generation is written to its folder, then handed to the place's worker (`cpt.bundle-put/1`
`put`), which copies it elsewhere: the copy may land there even when the worker then fails
(half way, a lost answer). A disposal asks the worker to `remove` the agreement's part from
each generation it was handed, as the log says; the worker may fail to remove it, and the next
disposal asks again (two disposals here).

Each lock, record, copy, answer and removal is one step.

Invariant:
* a copy the worker holds is always one the log still names as handed over and not removed
  (so a disposal finds it, now or the next time); but for the copy in flight while the pack
  holds the label lock, which no disposal can run beside.

Variants:
* the handover recorded only once the worker answers ok                -> counterexample
  (the copy landed, the worker failed: no line names it)
* the removal recorded before the worker confirms it                   -> counterexample
  (the worker failed to remove it: the log says it is gone)
* the handover recorded under the lock, the worker run after it        -> counterexample
  (the disposal ran between: it removed nothing, then the copy landed)
* the fix: under the label lock, recorded before it is handed over, a removal recorded only
  once the worker confirms it                                         -> holds
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PACKS = 2
DISPOSALS = 2


def model(record_first, confirm_first, put_in_lock):
    # state: (owner, ppc, packs, intents, remote, removed, dpc, disposals, targets)
    #   intents: generations the log names as handed over; removed: those it names removed
    #   there; remote: the copies the worker holds.
    init = (None, "lock", 0, frozenset(), frozenset(), frozenset(), "lock", 0, frozenset())

    def actions(s):
        owner, ppc, packs, intents, remote, removed, dpc, disposals, targets = s
        res = []
        g = packs + 1

        def p(pc, label, **kw):
            v = dict(owner=owner, packs=packs, intents=intents, remote=remote)
            v.update(kw)
            res.append((f"pack: {label}", (v["owner"], pc, v["packs"], v["intents"], v["remote"], removed, dpc, disposals, targets)))

        if packs < PACKS:
            if ppc == "lock" and owner is None:
                p("write", "takes the label lock", owner="pack")
            elif ppc == "write":
                nxt = "copy" if put_in_lock else "unlock"
                if record_first:
                    p(nxt, "writes the generation, records it handed over", intents=intents | {g})
                else:
                    p(nxt, "writes the generation")
            elif ppc == "unlock":
                p("copy", "unlocks before the worker runs", owner=None)
            elif ppc == "copy":
                p("answer", "the worker copies it there", remote=remote | {g})
            elif ppc == "answer":
                free = None if owner == "pack" else owner
                # The worker answers ok, or fails after the copy landed.
                ok_intents = intents if record_first else intents | {g}
                p("lock", "the worker answers ok" + ("" if record_first else ": recorded now"), owner=free, packs=packs + 1, intents=ok_intents)
                p("lock", "the worker fails" + ("" if record_first else ": nothing recorded"), owner=free, packs=packs + 1)

        def d(pc, label, **kw):
            v = dict(owner=owner, remote=remote, removed=removed, disposals=disposals, targets=targets)
            v.update(kw)
            res.append((f"dispose: {label}", (v["owner"], ppc, packs, intents, v["remote"], v["removed"], pc, v["disposals"], v["targets"])))

        if disposals < DISPOSALS:
            if dpc == "lock" and owner is None:
                d("read", "takes the label lock", owner="dispose")
            elif dpc == "read":
                d("ask", f"reads the log: handed over {sorted(intents - removed)}", targets=intents - removed)
            elif dpc == "ask":
                if confirm_first:
                    d("unlock", "the worker removes each, confirms; recorded", remote=remote - targets, removed=removed | targets)
                    d("unlock", "the worker fails: nothing recorded")
                else:
                    d("unlock", "records each removed, the worker removes them", remote=remote - targets, removed=removed | targets)
                    d("unlock", "records each removed, the worker fails", removed=removed | targets)
            elif dpc == "unlock":
                d("lock", "done, unlocks", owner=None, disposals=disposals + 1, targets=frozenset())
        return res

    def invariant(s):
        owner, ppc, packs, intents, remote, removed = s[:6]
        # The copy in flight while the pack holds the lock: no disposal runs before its answer.
        flight = {packs + 1} if ppc == "answer" and owner == "pack" else set()
        lost = remote - (intents - removed) - flight
        return f"the worker holds {sorted(lost)}, which the log does not name as still there" if lost else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A14 a worker carrying generations on while a disposal runs")
    ok &= not report("recorded once the worker answers ok (expect a counterexample)", check(*model(False, True, True)))
    ok &= not report("removal recorded before the worker confirms (expect a counterexample)", check(*model(True, False, True)))
    ok &= not report("the worker run after the lock (expect a counterexample)", check(*model(True, True, False)))
    ok &= report("with the fix: under the lock, recorded before, removal recorded on confirmation", check(*model(True, True, True)))
    sys.exit(0 if ok else 1)
