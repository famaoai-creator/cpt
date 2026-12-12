"""E13: a matter's change brought onto the newest base, stopped at any step
(kits/software-factory/bin/dev-mcp.py `onto_newest`, asked for by verify with newest_base).

Two files: `a`, which the matter changes and main may change too (then they conflict), and
`b`, which only main changes. Main moves at most MOVES times. A file's content is the set of
the edits in it ("m" the matter's, "1", "2" main's) and whether it holds conflict marks.
  main      main moves: it edits `b`, and `a` too or not. Any time.
  verify    asked when nobody else uses the tree (the state's exclusive key). Its steps:
            fetch; marks left: a failure; on the newest already: the tests; else the change
            is kept, the files of the merge are put in the tree, HEAD moves, the tests run.
  stop      the connector dies between two steps (the next verify begins again)
  resolve   the implementer makes of the two sides one content with both, without marks

Putting the files in the tree is one step here: git checks every file first. Dying inside it
leaves some files old; the kept change is what recovers that (N1 says it is there).

Invariants:
  N1 the matter's edit is in the tree, or in the change kept before the tree was touched
  N2 what differs from HEAD never takes main's edits back (publish would undo main's work)
  N3 what the tests pass on holds the matter's edit and all of the main that was fetched,
     and no conflict marks

`head_first=True`: HEAD moves before the files are put in the tree (a mutation).
`blind=True`: the marks of an earlier conflict are not looked for (a mutation).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MOVES = 2
NONE = frozenset()


def merged(base, ours, theirs):
    """A three-way merge of one file: (edits, marks). Both sides changed: a conflict, unless
    one side already holds the other's edits."""
    (edits, marks) = ours
    if theirs == base or edits == theirs:
        return ours
    if edits == base and not marks:
        return (theirs, False)
    return (edits | theirs, True)


def model(head_first=False, blind=False):
    # state: (mains, head, tree, kept, step, fetched, bad)
    #   mains: main's commits so far, each (a, b); head, fetched: which of them
    #   tree: (a, b), each (edits, marks); kept: the tree kept before it was touched
    init = (((NONE, NONE),), 0, ((frozenset("m"), False), (NONE, False)), None, "idle", 0, "")

    def actions(s):
        mains, head, tree, kept, step, fetched, bad = s
        if bad:
            return []
        out = []

        def to(label, **kw):
            d = dict(mains=mains, head=head, tree=tree, kept=kept, step=step, fetched=fetched, bad=bad)
            d.update(kw)
            out.append((label, (d["mains"], d["head"], d["tree"], d["kept"], d["step"], d["fetched"], d["bad"])))

        if len(mains) <= MOVES:
            a, b = mains[-1]
            edit = frozenset(str(len(mains)))
            to("main moves (b)", mains=mains + ((a, b | edit),))
            to("main moves (a and b)", mains=mains + ((a | edit, b | edit),))

        marks = any(m for _, m in tree)
        if step == "idle":
            to("verify: fetches the newest main", step="fetched", fetched=len(mains) - 1)
            if marks:
                to("the implementer resolves the conflict", tree=tuple((e, False) for e, _ in tree))
            return out

        to("the connector dies", step="idle")
        new = tuple(merged(b, o, t) for b, o, t in zip(mains[head], tree, mains[fetched]))
        if step == "fetched":
            if marks and not blind:
                to("verify: marks left: a failure", step="idle")
            elif head == fetched:
                to("verify: on the newest main already", step="test")
            else:
                to("verify: keeps the change", step="kept", kept=tree)
        elif step == "kept":
            if head_first:
                to("verify: moves HEAD", head=fetched, step="files", kept=(kept, new))
            else:
                to("verify: puts the merge in the tree", tree=new, step="head")
        elif step == "files":
            to("verify: puts the merge in the tree", tree=kept[1], kept=kept[0], step="test")
        elif step == "head":
            to("verify: moves HEAD", head=fetched, step="idle" if marks else "test")
        elif step == "test":
            why = ""
            if marks:
                why = "N3: tested with conflict marks in the tree"
            elif any(not want <= have for want, (have, _) in zip(mains[fetched], tree)) or "m" not in tree[0][0]:
                why = "N3: tested without main's news or the change"
            to("verify: the tests run", step="idle", bad=why)
        return out

    def invariant(s):
        mains, head, tree, kept, _, _, bad = s
        if bad:
            return bad
        if "m" not in tree[0][0] and (kept is None or "m" not in kept[0][0]):
            return "N1: the matter's edit is lost"
        if any(not have <= edits for have, (edits, _) in zip(mains[head], tree)):
            # With HEAD first this is so between the two steps too; it is the resting tree
            # (nothing under way) that publish could take.
            if s[4] == "idle":
                return "N2: the tree takes main's edits back"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E13 a matter's change brought onto the newest base")
    ok &= not report("HEAD moves before the files (expect N2: the old files undo main's edits)", check(*model(head_first=True)))
    ok &= not report("the marks of an earlier conflict are not looked for (expect N3)", check(*model(blind=True)))
    ok &= report("as written: N1, N2, N3", check(*model()))
    sys.exit(0 if ok else 1)
