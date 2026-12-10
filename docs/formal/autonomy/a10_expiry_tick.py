"""A10: a compartment's end, while two ticks run and the person extends it (src/expiry.rs
`tick`, `once`; src/cli/autonomy.rs `autonomy_tick`'s close; src/label.rs `lock`, `set`).

`cpt autonomy tick` reads each label; for a compartment past its until and grace it records
`compartment-expired` once, then, with `end = "close"`, asks a `close` rule and closes it.
Two ticks may run at once (a loop and a person). Meanwhile the person extends the until
(`cpt label set`, which takes the label's lock), so the compartment is open again.

Each read, mark, append, lock and close is one step.

Invariants:
* `compartment-expired` is in the log at most once;
* no tick closes the compartment after the person extended it.

Variants:
* before: "once" as "the log has no such line, then append" (two steps), no mark
                                                                     -> counterexample (twice)
* the fix's mark (create_new of <state>/expiry/<c>@<until>.expired) before the append
                                                                     -> holds (once)
* close as soon as the rule decides, on what the tick read            -> counterexample (closes it extended)
* the fix: under the label lock, read the label again and close only if it is still ended
                                                                     -> holds
* the fix, while the person edits the label by hand (no lock)         -> counterexample (a limit)
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TICKS = (0, 1)


def model(mark, recheck, person_by_hand=False):
    # state: (ended, owner, mark_taken, logged, closed, bad_close, pcs, seen, ppc)
    #   ended: the label says it is past its until and grace; the person's extension makes it False.
    init = (True, None, False, 0, False, False, ("read", "read"), (None, None), "start")

    def actions(s):
        ended, owner, taken, logged, closed, bad, pcs, seen, ppc = s
        out = []

        def t(i, pc, label, **kw):
            v = dict(ended=ended, owner=owner, taken=taken, logged=logged, closed=closed, bad=bad, seen=seen)
            v.update(kw)
            p = list(pcs)
            p[i] = pc
            out.append((f"tick {i}: {label}", (v["ended"], v["owner"], v["taken"], v["logged"], v["closed"], v["bad"], tuple(p), v["seen"], ppc)))

        for i in TICKS:
            pc = pcs[i]
            if pc == "read":
                sn = list(seen)
                sn[i] = ended
                t(i, ("claim" if mark else "look") if ended else "done", f"reads the label: {'ended' if ended else 'open'}", seen=tuple(sn))
            elif pc == "claim":
                if taken:
                    t(i, "close?", "the mark is there: recorded already")
                else:
                    t(i, "append", "creates the mark", taken=True)
            elif pc == "look":
                t(i, "close?" if logged else "append", f"the log has {logged} compartment-expired")
            elif pc == "append":
                t(i, "close?", "appends compartment-expired", logged=logged + 1)
            elif pc == "close?":
                if recheck:
                    if owner is None:
                        t(i, "reread", "takes the label lock", owner=i)
                elif not closed:
                    # Closes on what it read, whatever the label says now.
                    t(i, "done", "the rule decides; closes it", closed=True, bad=bad or not ended)
                else:
                    t(i, "done", "closed already")
            elif pc == "reread":
                if ended and not closed:
                    t(i, "close", "reads it again: still ended; the rule decides")
                else:
                    t(i, "unlock", f"reads it again: {'closed already' if closed else 'open now'}: not closed")
            elif pc == "close":
                t(i, "unlock", "closes it", closed=True, bad=bad or not ended)
            elif pc == "unlock":
                t(i, "done", "lets go of the lock", owner=None if owner == i else owner)

        # The person extends the until (cpt label set takes the lock; by hand, none).
        def p(pc, label, **kw):
            v = dict(ended=ended, owner=owner)
            v.update(kw)
            out.append((f"person: {label}", (v["ended"], v["owner"], taken, logged, closed, bad, pcs, seen, pc)))

        if ppc == "start" and not closed:
            if person_by_hand:
                p("write", "starts editing by hand")
            elif owner is None:
                p("write", "cpt label set: takes the lock", owner="person")
        elif ppc == "write":
            p("unlock", "writes a later until: open again", ended=False)
        elif ppc == "unlock":
            p("done", "done", owner=None if owner == "person" else owner)
        return out

    def invariant(s):
        if s[3] > 1:
            return "compartment-expired is in the log twice"
        if s[5]:
            return "a tick closed the compartment the person had extended"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A10 a compartment's end: two ticks, and the person extending it")
    ok &= not report("before: look in the log, then append (expect a counterexample)", check(*model(False, True)))
    ok &= report("with the mark: compartment-expired once", check(*model(True, True)))
    ok &= not report("close on what the tick read (expect a counterexample)", check(*model(True, False)))
    ok &= report("with the fix: read again under the label lock, close only if still ended", check(*model(True, True)))
    ok &= not report("the fix, the person edits by hand (expect a counterexample: a limit)", check(*model(True, True, person_by_hand=True)))
    sys.exit(0 if ok else 1)
