"""C14: the person accepts the operator's files as they were shown (src/ext.rs `accept_shown`).

A face shows what changed (`cpt ext changes`) with the fingerprint of all the files, the person
reads it and accepts. A program of the operator may write a file at any moment
(`cpt config put`; an editor takes no lock of cpt). `accept_shown` reads the fingerprint once,
compares it with the shown one, and records what it compared.

Invariant: what is recorded as accepted is what the person was shown (S), never another (U).
Before: no comparison. A comparison followed by a second read (`reread`) is not enough either.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(compare, reread):
    # state: (file, pc, read, accepted)
    init = ("S", "shown", None, None)

    def actions(s):
        file, pc, got, accepted = s
        acts = [("a program writes the file (%s)" % n, (n, pc, got, accepted)) for n in ("S", "U") if n != file]
        if pc == "shown":
            acts.append(("accept: reads the fingerprint (%s)" % file, (file, "read", file, accepted)))
        elif pc == "read":
            if compare and got != "S":
                acts.append(("accept: not what was shown: refused", (file, "refused", got, accepted)))
            else:
                acts.append(("accept: goes on", (file, "record", got, accepted)))
        elif pc == "record":
            what = file if reread else got
            acts.append(("accept: records %s" % what, (file, "done", got, what)))
        return acts

    def invariant(s):
        return "accepted what the person was not shown" if s[3] not in (None, "S") else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C14 what is accepted is what was shown")
    ok &= not report("without the shown fingerprint (expect a counterexample)", check(*model(compare=False, reread=False)))
    ok &= not report("compared, then read again (expect a counterexample)", check(*model(compare=True, reread=True)))
    ok &= report("compared, and what was compared is recorded", check(*model(compare=True, reread=False)))
    sys.exit(0 if ok else 1)
