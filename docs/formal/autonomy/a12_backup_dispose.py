"""A12: a backup made while an agreement ends and its disposal runs (src/backup.rs `plan`,
`pack`, `remove_part`; src/dispose.rs `dispose`; src/label.rs `lock`).

A generation may hold an agreement's part while the agreement is in force. `cpt backup pack`
plans (it reads that the agreement is in force), writes the generation, then records it in the
log. Meanwhile the agreement's until passes (the clock never goes back: `clock::today`), and
its disposal (`cpt agreement dispose`, or a dispose rule in the tick) reads the log for the
generations holding the part, removes the part from each, and is complete.

Each read, lock, write, record and removal is one step.

Invariant:
* once the disposal is complete, no generation on the disk holds the agreement's part.

Variants:
* before: pack and dispose without the label lock, pack writes what it planned
                                                                     -> counterexample
* pack and dispose under the lock, pack writes what it planned       -> counterexample
  (planned while in force, the disposal finished before pack took the lock)
* pack reads the agreement again, but neither takes the lock         -> counterexample
  (written after the disposal read the log)
* the fix: both under the compartment's label lock, and pack reads the agreement again
  under it (an agreement that ended goes in no more)                 -> holds
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PACKS = 2  # two backups, one after the other (a person and the tick)


def model(locks, recheck):
    # state: (clock, disk, logged, owner, ppc, packs, gen, dpc, targets, complete)
    #   clock: "in" or "ended"; disk: generations holding the part; logged: those the log names.
    init = ("in", frozenset(), frozenset(), None, "plan", 0, 0, "wait", frozenset(), False)

    def actions(s):
        clock, disk, logged, owner, ppc, packs, gen, dpc, targets, complete = s
        res = []
        if clock == "in":
            res.append(("clock: the agreement's until passes", ("ended",) + s[1:]))

        def p(pc, label, **kw):
            v = dict(disk=disk, logged=logged, owner=owner, packs=packs, gen=gen)
            v.update(kw)
            res.append((f"pack: {label}", (clock, v["disk"], v["logged"], v["owner"], pc, v["packs"], v["gen"], dpc, targets, complete)))

        if ppc == "plan" and packs < PACKS:
            if clock == "in":
                p("lock", "plans: the agreement is in force, its part goes in", gen=packs + 1)
            else:
                p("plan", "plans: the agreement has ended, no part", packs=packs + 1)
        elif ppc == "lock":
            if not locks:
                p("check", "starts (no lock)")
            elif owner is None:
                p("check", "takes the label lock", owner="pack")
        elif ppc == "check":
            if recheck and clock == "ended":
                p("unlock", "reads the agreement again: ended, plan again")
            else:
                p("write", "writes the generation" if not recheck else "reads again: in force; writes the generation")
        elif ppc == "write":
            p("record", "the generation is on the disk", disk=disk | {gen})
        elif ppc == "record":
            p("unlock", "records it in the log", logged=logged | {gen})
        elif ppc == "unlock":
            p("plan", "done", owner=None if owner == "pack" else owner, packs=packs + 1)

        def d(pc, label, **kw):
            v = dict(disk=disk, owner=owner, targets=targets, complete=complete)
            v.update(kw)
            res.append((f"dispose: {label}", (clock, v["disk"], logged, v["owner"], ppc, packs, gen, pc, v["targets"], v["complete"])))

        if dpc == "wait" and clock == "ended":
            if not locks:
                d("read", "starts (no lock)")
            elif owner is None:
                d("read", "takes the label lock", owner="dispose")
        elif dpc == "read":
            d("remove", f"reads the log: generations {sorted(logged)}", targets=logged)
        elif dpc == "remove":
            d("complete", "removes the part from each", disk=disk - targets)
        elif dpc == "complete":
            d("done", "is complete", complete=True, owner=None if owner == "dispose" else owner)
        return res

    def invariant(s):
        disk, complete = s[1], s[9]
        return f"the disposal is complete, and generations {sorted(disk)} still hold the part" if complete and disk else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A12 a backup while its agreement ends and is disposed of")
    ok &= not report("before: no lock, pack writes what it planned (expect a counterexample)", check(*model(False, False)))
    ok &= not report("the lock, pack writes what it planned (expect a counterexample)", check(*model(True, False)))
    ok &= not report("pack reads again, no lock (expect a counterexample)", check(*model(False, True)))
    ok &= report("with the fix: both under the label lock, pack reads the agreement again under it", check(*model(True, True)))
    sys.exit(0 if ok else 1)
