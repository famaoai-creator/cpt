"""A tick's matters, folded once and brought on by the lines the log gains.

Code: src/matter.rs `Folded`, `tick_one`; src/index.rs `matters_from`; crates/cpt-work/src/matter.rs `fold_into`
Property: what the tick holds each time it asks is the fold of every matter line of its compartment the index holds then: none left out, none folded twice (F1)
Result: holds in all reachable states. Reading on from the index's line count as the tick loaded it folds a line twice, or leaves one out (the known-bad variant)

`tick_one` asked for the compartment's matters before every matter and every move, and each
time folded the whole history. Now it keeps the fold and the log's line after the last one
folded (`next`); asking again loads the index (which takes in what the log gained), reads
the compartment's matter lines from `next` on, folds them in, and sets `next` after the last
line read.

The tick appends lines itself (under the compartment's matter lock); others append lines
too, of this compartment (a person's move takes the same lock, a fact given does not) and
of others. An index a process loaded may show lines another process took in after: the
query sees what the database holds when it runs, not what it held at the load. So `next`
comes from the lines read, not from the line count of the load.

A line is its number; the fold is the list of this compartment's lines, in order (a line
folded twice would count a visit twice; one left out would lose a move).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX_LINES = 4


def model(next_from_lines_read=True):
    # state: (log: tuple of "c" (this compartment) / "o" (another), lines the index holds,
    #         the tick: (next, folded, step, lines counted at its load), why wrong)
    init = ((), 0, (0, (), "idle", 0), None)

    def actions(st):
        log, held, (nxt, folded, step, counted), bad = st
        out = []
        if bad:
            return out
        if len(log) < MAX_LINES:
            for who in ("c", "o"):
                out.append((f"a line of {'this' if who == 'c' else 'another'} compartment is appended", (log + (who,), held, (nxt, folded, step, counted), bad)))
        if held < len(log):
            out.append(("another process takes the new lines in", (log, len(log), (nxt, folded, step, counted), bad)))
        if step == "idle":
            # index::load: this process takes in what the log has, and notes the count.
            out.append(("tick: load the index", (log, len(log), (nxt, folded, "loaded", len(log)), bad)))
        else:
            rows = [i for i in range(nxt, held) if log[i] == "c"]
            folded2 = folded + tuple(rows)
            if next_from_lines_read:
                nxt2 = rows[-1] + 1 if rows else nxt
            else:
                nxt2 = counted
            want = tuple(i for i in range(held) if log[i] == "c")
            wrong = None if folded2 == want else f"F1: the tick holds lines {folded2}, the index holds {want}"
            out.append(("tick: read the lines from next on and fold them in", (log, held, (nxt2, folded2, "idle", counted), wrong)))
        return out

    return init, actions, lambda st: st[3]


if __name__ == "__main__":
    ok = True
    print("matter: a tick's fold brought on")
    ok &= not report("next from the line count of the load (expect a line twice or left out)", check(*model(False)))
    ok &= report("as written: next after the last line read", check(*model()))
    sys.exit(0 if ok else 1)
