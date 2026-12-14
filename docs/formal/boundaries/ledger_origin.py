"""A malformed origin on a decisions ledger line never widens what an issue may be sent to.

Code: crates/cpt-work/src/ledger.rs `fold` (`field`, `malformed`); src/ledger.rs `issues`,
    `note_read`, `record` and `Origin` (each mark checked as it is read);
    src/mcp.rs `decisions` and the session digest; src/channel.rs `refusal` as the send
Property: a session shown an issue has taken in the owner of every line it was shown,
    so it never sends another compartment's information where that owner did not agree
    (L1). A line that cannot be read refuses its own case only: another case of the
    compartment still reads (L2).
Result: holds in all 839 reachable states. The fold before this
    change, which read a malformed `carries` as empty, sends company-c's information
    on (3 steps: a line of C with a malformed owner, read, send).

The steps: lines are appended to two cases of compartment B. Each line carries either
nothing (B's own) or the mark of C, and is written well-formed or malformed (a bad
owner, a carries that is not an array, a bad evidence entry are one case here: the
field does not read). A session reads one case (the fold, then `note_read` of what it
carries into the run) or sends what it was shown on a channel that C did not agree
to; the send is refused while the run carries C's mark (`channel::refusal`).
The fold reads the lines of one case. `issues` with no case folds every case, so a
malformed line refuses that list too; the model reads per case, as the tools that
decide (`decides`, `standing`, `record`) do.
Out of the model: whether a well-formed mark is true (the index verifies the chain it
was copied from), and repairing the log (`cpt audit verify`, `cpt audit restore`). The
index's own kept origins (src/index.rs `origin_of`, what `session_carries` and a file's
tags read) follow the same rule, refused rather than read as none, and are not modelled
separately: `cpt audit verify` rebuilds them from the log.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from explore import check, report  # noqa: E402

CASES = ("x", "y")
MAX_LINES = 3


def model(lenient):
    # state: (lines, taint, shown, leaked)
    #   lines: tuple of (case, owner: "B" | "C", ok: bool)
    #   taint: whether the run carries C's mark; shown: whether it was shown C's information
    init = ((), False, False, False)

    def fold(lines, case):
        """What the fold gives: (refused, shows C's information, carries C's mark)."""
        of = [l for l in lines if l[0] == case]
        if not lenient and any(not ok for _, _, ok in of):
            return True, False, False
        shows = any(o == "C" for _, o, _ in of)
        marks = any(o == "C" and ok for _, o, ok in of)
        return False, shows, marks

    def actions(s):
        lines, taint, shown, leaked = s
        out = []
        if len(lines) < MAX_LINES:
            for case in CASES:
                for owner in ("B", "C"):
                    for ok in (True, False):
                        out.append((f"append to {case}: {owner}{'' if ok else ' (malformed)'}", (lines + ((case, owner, ok),), taint, shown, leaked)))
        for case in CASES:
            refused, shows, marks = fold(lines, case)
            if refused:
                out.append((f"read {case}: refused", s))
            else:
                out.append((f"read {case}", (lines, taint or marks, shown or shows, leaked)))
        if not taint:
            out.append(("send on a channel C did not agree to", (lines, taint, shown, leaked or shown)))
        return out

    def invariant(s):
        lines, _, _, leaked = s
        if leaked:
            return "L1: C's information went where C did not agree"
        for case in CASES:
            other = [l for l in lines if l[0] != case]
            mine = [l for l in lines if l[0] == case]
            if all(ok for _, _, ok in mine) and fold(lines, case)[0]:
                return f"L2: case {case} has no malformed line, yet it is refused ({other})"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("ledger origin: a malformed origin never widens where an issue goes")
    ok = report("refused when malformed (now)", check(*model(lenient=False)))
    ok &= not report("read as empty (before; expect L1)", check(*model(lenient=True)))
    sys.exit(0 if ok else 1)
