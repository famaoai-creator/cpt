"""E5: a calendar's proposal is accepted at most once, and an accepted one keeps its times
(src/agenda_in.rs: propose, accept, decline, decided, calendared; src/cli/agenda.rs;
src/queue.rs decide "agenda"; src/intake.rs land_with).

Proposals of a compartment are one file, <state>/agenda/<c>.json, read whole, changed, and
saved whole (write a temp file, rename). The agenda's entries are rows of the audit log.
One proposal p1 (Add, 10:00) waits. Actors:
  A1  the person: cpt agenda accept p1          (or the queue)
  A2  a rule:     cpt agenda accept p1          (a program under an `agenda` rule)
  I   an intake poll: the same calendar again, its event unchanged (propose finds the same
      proposal and makes none, but saves the file it read).
accept:  find (read the file): p1 proposed? -> agenda::add (an entry, 10:00) -> decided:
         read the file, p1 proposed? -> accepted, save.
propose: agenda::list -> read the file -> (nothing new) -> save what it read.
`old=True`: no lock; each read, write and save is its own step.
Fixed: accept (find .. decided) and propose (list .. save) each run under the compartment's
proposals lock, <state>/agenda/<c>.lock: one step each.

Invariants:
  G1 at most one agenda entry from p1
  G2 once p1 is accepted it stays accepted (with the times it was accepted with): what
     calendared() compares the entry's time with is not lost
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

ACCEPTORS = ("A1", "A2")


def model(old=False, one=False):
    # state: (file_state, entries, ever_accepted, pcs(A1, A2, I), i_copy, bad)
    init = ("proposed", 0, False, ("find", "done" if one else "find", "list"), "", "")

    def actions(s):
        fstate, entries, ever, pcs, icopy, bad = s
        if bad:
            return []
        out = []

        def mk(k, pc2, *, fstate=fstate, entries=entries, ever=ever, icopy=icopy, label, who):
            p2 = pcs[:k] + (pc2,) + pcs[k + 1:]
            why = ""
            if entries > 1:
                why = f"G1: {entries} agenda entries from p1"
            elif ever and fstate != "accepted":
                why = f"G2: p1 was accepted and reads as {fstate} again"
            out.append((f"{who}: {label}", (fstate, entries, ever or fstate == "accepted", p2, icopy, why)))

        for k, a in enumerate(ACCEPTORS):
            pc = pcs[k]
            if old:
                if pc == "find":
                    if fstate == "proposed":
                        mk(k, "add", label="find: p1 proposed", who=a)
                    else:
                        mk(k, "done", label=f"find: p1 {fstate}, refuse", who=a)
                elif pc == "add":
                    mk(k, "decided", entries=entries + 1, label="agenda::add (entry 10:00)", who=a)
                elif pc == "decided":
                    if fstate == "proposed":
                        mk(k, "done", fstate="accepted", label="decided: read, proposed -> accepted, save", who=a)
                    else:
                        mk(k, "done", label="decided: not waiting (the entry stays)", who=a)
            elif pc == "find":
                if fstate == "proposed":
                    mk(k, "done", fstate="accepted", entries=entries + 1, label="under the lock: proposed -> entry, accepted", who=a)
                else:
                    mk(k, "done", label=f"under the lock: p1 {fstate}, refuse", who=a)
        pc = pcs[2]
        if old:
            if pc == "list":
                mk(2, "read", label="agenda::list", who="I")
            elif pc == "read":
                mk(2, "save", icopy=fstate, label=f"read the proposals (p1 {fstate})", who="I")
            elif pc == "save":
                mk(2, "done", fstate=icopy, label=f"save what it read (p1 {icopy})", who="I")
        elif pc == "list":
            mk(2, "done", label="under the lock: list, read, nothing new, save", who="I")
        return out

    def invariant(s):
        return s[5] or None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E5 a calendar proposal: accepted once, its times kept")
    ok &= not report("before the fix (expect: two entries, or an accept undone)", check(*model(old=True)))
    ok &= not report("before the fix, one accept (expect: the intake's save undoes it)", check(*model(old=True, one=True)))
    ok &= report("as fixed: G1, G2", check(*model()))
    sys.exit(0 if ok else 1)
