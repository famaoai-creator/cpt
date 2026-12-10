"""C6: a program places an item in a drop source (`cpt intake put`, src/intake.rs `put`).

Two programs put an item of the same name at once (P0 with text A, P1 with text B), while
the source's poll reads the folder. Each writes its text under its own dot name (a poll
skips dot names), then links it to the name (fails if the name is there), removes its dot
file, and writes the audit line (or, when that fails, removes the item it linked).

Invariants: the item at the name is whole, one program's text, never replaced once there;
at most one program reports success; a poll never reads a partial item; an item a poll took
from a program that reported success is on the record (its put line).

Not claimed: when the put line cannot be written, the item is removed, but a poll may have
taken it in between. That poll's own line (`cpt intake`, `poll`, `landed`) still records
it, with its path; the program is told the put failed.

Known-bad variants: writing straight to the name (a poll reads it half written), and
renaming over it instead of linking (the second program replaces the first's item).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TEXT = ("A", "B")


def model(direct=False, rename=False):
    # state: (item, procs, polled, audited, ok)
    #   item: None | (text, whole)        what is at the name
    #   procs: per program: "start" | "tmp" | "linked" | "done" | "lost"
    #   polled: tuple of items a poll read
    #   audited: frozenset of texts on the record; ok: texts reported as put
    init = (None, ("start", "start"), (), frozenset(), frozenset())

    def actions(s):
        item, procs, polled, audited, ok = s
        out = []
        for i, p in enumerate(procs):
            t = TEXT[i]

            def at(q, i=i):
                return procs[:i] + (q,) + procs[i + 1:]

            if p == "start":
                if direct:
                    # Open the name and write: first half, then the rest.
                    if item is None:
                        out.append((f"p{i} starts writing the name", ((t, False), at("tmp"), polled, audited, ok)))
                    else:
                        out.append((f"p{i} finds it there", (item, at("done"), polled, audited, ok)))
                else:
                    out.append((f"p{i} writes its dot file", (item, at("tmp"), polled, audited, ok)))
            elif p == "tmp":
                if direct:
                    out.append((f"p{i} finishes writing", ((t, True), at("linked"), polled, audited, ok)))
                elif rename or item is None:
                    out.append((f"p{i} moves it in", ((t, True), at("linked"), polled, audited, ok)))
                else:
                    out.append((f"p{i} finds it there", (item, at("done"), polled, audited, ok)))
            elif p == "linked":
                out.append((f"p{i} audits", (item, at("done"), polled, audited | {t}, ok | {t})))
                # The audit line cannot be written: the item goes.
                if item and item[0] == t:
                    out.append((f"p{i} cannot audit, removes it", (None, at("lost"), polled, audited, ok)))
        if item is not None and len(polled) < 3:
            out.append(("poll reads", (item, procs, polled + (item,), audited, ok)))
        return out

    def invariant(s):
        item, procs, polled, audited, ok = s
        if len(ok) > 1:
            return "two programs were told their item is there"
        for r in polled:
            if not r[1]:
                return "a poll read an item half written"
        if item is not None and ok and item[0] not in ok:
            return "the item a program was told is there was replaced"
        for r in polled:
            if r[0] in ok and r[0] not in audited:
                return "a poll took a reported item no put line accounts for"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("C6 cpt intake put: whole, never replaced, one success")
    good = True
    good &= not report("write straight to the name (expect a counterexample)", check(*model(direct=True)))
    good &= not report("rename over the name (expect a counterexample)", check(*model(rename=True)))
    good &= report("put as in src/intake.rs", check(*model()))
    sys.exit(0 if good else 1)
