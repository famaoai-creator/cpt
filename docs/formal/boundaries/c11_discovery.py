"""C11: finding the compartments while builds make and remove folders (src/run.rs
`discover_compartments`).

The walk lists a folder, then each folder it saw there. Meanwhile the build's folder T may go
at any moment. Compartment B, which is not moved, may be in a folder the walk cannot read.

Invariants: a walk that answers has found B (a decision taken without B would treat its
folder as no one's); a walk is refused only for a folder that is there and cannot be read.

Not claimed: a compartment's folder that a person moves during the walk may be missed. That
was so before too (moved out before its parent is listed, into a folder already listed).

Known-bad variants: any listing error refuses (before 2026-12-12: T going refuses calls of
every compartment), and any listing error is skipped (B is missed when it cannot be read).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(skip, readable):
    # state: (T there, folders still to list, found, answer)
    init = (True, ("root",), frozenset(), None)

    def actions(s):
        there, todo, found, answer = s
        out = []
        if there:
            out.append(("the build removes T", (False, todo, found, answer)))
        if answer is not None:
            return out
        if not todo:
            return out + [("the walk answers", (there, todo, found, "ok"))]
        d, rest = todo[-1], todo[:-1]
        if d == "root":
            seen = ("B",) + (("T",) if there else ())
            return out + [("lists the root", (there, rest + seen, found, None))]
        error = "gone" if d == "T" and not there else "unreadable" if d == "B" and not readable else None
        if error is None:
            return out + [(f"lists {d}", (there, rest, found | {d}, None))]
        if error in skip:
            return out + [(f"skips {d} ({error})", (there, rest, found, None))]
        return out + [(f"stops at {d} ({error})", (there, rest, found, error))]

    def invariant(s):
        _, _, found, answer = s
        if answer == "ok" and "B" not in found:
            return "the walk answered without B"
        if answer == "gone":
            return "a folder that is gone stopped the walk"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("C11 finding compartments while a build runs")
    good = True
    good &= not report("every error refuses (expect a counterexample)", check(*model(set(), True)))
    good &= not report("every error is skipped (expect a counterexample)", check(*model({"gone", "unreadable"}, False)))
    for readable in (True, False):
        good &= report(f"as in src/run.rs, B readable: {readable}", check(*model({"gone"}, readable)))
    sys.exit(0 if good else 1)
