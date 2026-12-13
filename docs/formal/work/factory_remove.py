"""The factory's implementer removes a file of its tree: nothing git does not hold is lost, and a
file left empty is named.

Code: kits/software-factory/bin/dev-mcp.py `remove`, `held_by_git`, `keep_copy`, `left_empty`
Property: the content of a file the connector removes is in a commit of the branch or in the kept
  copies (R1); a file the change left empty, where the base had it with content or not at all, is
  named by checks and publish in every round, also after a round's commit (R2)
Result: holds in every reachable state for each content of the file at the base (running it
  prints how many). Each of the three known-bad variants gives a counterexample

State: the file's content at the base (none, empty, or a version), in the tree, at HEAD, every
content a commit of the branch holds, the kept copies, and whether a place for copies is set.

Steps:
  implementer: writes a version or an empty file, or asks for remove.
  publish:     commits the tree (one more commit on the branch, HEAD moves).
  checks:      may run in any state: what it names is checked in every state.

Known-bad variants: removed with no copy, as an emptied file was before (R1); "git holds it"
taken as "git tracks it" (R1: a change after the last commit is lost); the empty files compared
with HEAD, not with the base the change forks from (R2: after a round's commit an emptied file is
no longer named).

Limits: one file and two versions. A rename moves the file in the tree and removes no content, so
it is not modelled. The bounds of a path (the tree, .git, the build's output, links) are checked
by the tests, not here.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

EMPTY, VERSIONS = 0, (1, 2)


def model(base, place=True, copy=True, content=True, fork=True):
    # (tree, head, commits, kept, wrong); None: no file
    init = (base, base, frozenset() if base is None else frozenset({base}), frozenset(), None)

    def actions(s):
        tree, head, commits, kept, wrong = s
        out = []

        def go(label, **new):
            v = dict(tree=tree, head=head, commits=commits, kept=kept, wrong=wrong)
            v.update(new)
            out.append((label, tuple(v.values())))

        if wrong:
            return out
        for v in (EMPTY, *VERSIONS):
            if tree != v:
                go(f"the implementer writes {v}", tree=v)
        if tree != head:
            go("publish commits the tree", head=tree, commits=commits if tree is None else commits | {tree})
        if tree is not None:
            held = tree == head if content else head is not None
            if held:
                now = kept
            elif copy and place:
                now = kept | {tree}
            elif copy:
                return out  # no place for a copy: refused, nothing changes
            else:
                now = kept
            lost = tree not in commits and tree not in now
            go("remove", tree=None, kept=now, wrong="R1: a removed content is in no commit and no copy" if lost else None)
        return out

    def invariant(s):
        tree, head, _, _, wrong = s
        if wrong:
            return wrong
        against = base if fork else head
        named = tree == EMPTY and against != EMPTY
        if tree == EMPTY and base != EMPTY and not named:
            return "R2: a file the change left empty is not named"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("The factory's implementer removes a file: nothing git does not hold is lost, an emptied file is named")
    for name, variant in [
        ("removed with no copy", dict(copy=False)),
        ("tracked taken as held", dict(content=False)),
        ("left empty compared with HEAD", dict(fork=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(1, **variant)))
    for base in (None, EMPTY, 1):
        ok &= report(f"the connector as written, the base's file {base}", check(*model(base)))
        ok &= report(f"the same without a place for copies, the base's file {base}", check(*model(base, place=False)))
    sys.exit(0 if ok else 1)
