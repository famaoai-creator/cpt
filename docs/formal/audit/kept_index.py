"""The index a hook call keeps open for its one call.

Code: src/index.rs `load`, `keep`, `kept`, `current`
Property: an index `load` hands out is one a load that opens the database now would hand out: of the file that is the tree's index, at the log's end, holding what it says it read (K1)
Result: holds in all reachable states. Without each of the three tests of `kept`, a call goes on with an index behind the log, of a file that is no longer the index, or one that holds fewer lines than it says (the three known-bad variants)

`cpt hook` answers one call in one process and asks for the index several times before it
appends a line. With `keep`, `load` hands out the index it opened last when
  the database file is the one it was opened from          (file)
  the database still says the position this index has      (pos)
  the log has nothing past that position                   (log)
and opens the database as always otherwise. Without `keep`, every load opens it.

Others meanwhile: any process appends a line; another process's load takes the new lines
in; `cpt audit verify` writes the index again as a new file; a load that finds the log does
not continue the index puts back a copy from an earlier seal before it reads on (the
database then holds fewer lines for a moment, under the index lock).

Not modelled: the contents (a line is a number); the log replaced by another of the same
length, which a load that opens the database does not see either.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX_LINES = 3
MAX_FILES = 2


def model(file=True, pos=True, log=True):
    # state: (log lines, database (file, lines held), kept (file, lines) or None, why wrong)
    init = (0, (0, 0), None, None)

    def actions(st):
        lines, db, kept, bad = st
        out = []
        if bad:
            return out
        if lines < MAX_LINES:
            out.append(("a line is appended", (lines + 1, db, kept, bad)))
        if db[1] < lines:
            out.append(("another process takes the new lines in", (lines, (db[0], lines), kept, bad)))
        if db[0] < MAX_FILES:
            out.append(("the index is written again as a new file", (lines, (db[0] + 1, lines), kept, bad)))
        if db[1] > 0:
            out.append(("another process puts back an earlier copy", (lines, (db[0], 0), kept, bad)))
        # This call asks for the index.
        reuse = kept is not None and (kept[0] == db[0] or not file) and (kept[1] == db[1] or not pos) and (kept[1] == lines or not log)
        if reuse:
            # What the kept connection reads: its own file (gone from the tree when another is there).
            holds = db[1] if kept[0] == db[0] else kept[1]
            wrong = None
            if kept[0] != db[0]:
                wrong = "K1: the index handed out is of a file that is no longer the tree's index"
            elif kept[1] != lines:
                wrong = f"K1: the index handed out read {kept[1]} lines of {lines}"
            elif holds < kept[1]:
                wrong = f"K1: the index handed out says {kept[1]} lines and holds {holds}"
            out.append(("load: the kept index", (lines, db, kept, wrong)))
        else:
            out.append(("load: open the database and read on", (lines, (db[0], lines), (db[0], lines), bad)))
        return out

    return init, actions, lambda st: st[3]


if __name__ == "__main__":
    ok = True
    print("index: the one a hook call keeps")
    ok &= not report("kept without looking at the log (expect an index behind the log)", check(*model(log=False)))
    ok &= not report("kept without looking at the file (expect an index of a file that is gone)", check(*model(file=False)))
    ok &= not report("kept without asking the database its position (expect fewer lines than it says)", check(*model(pos=False)))
    ok &= report("as written: kept only while a new load would read nothing", check(*model()))
    sys.exit(0 if ok else 1)
