"""An upgrade never overwrites a customized copy, and never breaks a pin in use.

Code: src/kit/customize.rs upgrade (placement, proc_plans), src/kit.rs copy_upstream
Property: an operator's edit of a working copy survives every upgrade (a copy is
replaced only while it still matches the pristine one); an upgrade never writes
the process file a label pins (a new version is a file of its own).
Result: overwrite safety holds in all 9 reachable states, the pin in all 73.
With overwriting in place (the reinstall shape), a customization is lost in 2
steps; with in-place process replacement the pinned file changes in 1.

One managed file, distribution versions 1-3, one operator edit. The pristine
copy (upstream/) is cpt-managed: the operator editing it directly is not
modelled (it is governed config, and degrading it only widens drift, never
narrows it). Crash-interrupted upgrades, forks and their merging are not
modelled: a fork's copy is never written by upgrade at all.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

V1, V3, MINE, GONE, LOST = 1, 3, "mine", None, "lost"


def overwrite(old=False):
    # (working, upstream, version distributed): pristine at the start.
    initial = (V1, V1, V1)

    def actions(s):
        if s == LOST:
            return
        w, u, d = s
        if w not in (MINE, GONE):
            yield "operator edits the copy", (MINE, u, d)
        if w is not GONE:
            yield "operator deletes the copy", (GONE, u, d)
        if w is MINE:
            yield "operator realigns with upstream", (u, u, d)
        if d < V3:
            v = d + 1
            if old:
                # What a reinstall did: written in place, whatever the copy held.
                w2 = v if w is not GONE else GONE
            elif w is GONE:
                w2 = GONE  # drift: a missing copy is not recopied
            elif w == u or w == v:
                w2 = v  # pristine (or already the new content): replaced
            else:
                w2 = w  # drift: a customized copy is untouched
            # However the decision was made, overwriting the operator's edit is the loss.
            if w is MINE and w2 is not MINE:
                yield f"upgrade to v{v}", LOST
            else:
                yield f"upgrade to v{v}", (w2, v, v)

    def invariant(s):
        if s == LOST:
            return "a customized copy was overwritten"
        if s[1] != s[2]:
            return "the pristine copy is not what the distribution last brought"

    return check(initial, actions, invariant)


def pin_in_use(old=False):
    # (pinned file, contents): the label pins one process file; an upgrade with a new
    # version of the process writes files, the person may move the pin.
    initial = ("fix-issue.toml", (("fix-issue.toml", 1),))
    VIOLATED = ("violated", ())

    def freeze(fs):
        return tuple(sorted(fs.items()))

    def actions(s):
        if s == VIOLATED:
            return
        pin, fs_t = s
        fs = dict(fs_t)
        # The operator edits the pinned file: the pin breaks (the hash no longer matches),
        # but the content is theirs to edit.
        yield "operator edits the pinned file", (pin, freeze({**fs, pin: "edited"}))
        new = max([c for c in fs.values() if isinstance(c, int)] + [0]) + 1
        if new <= 3:
            if old:
                # In place: the file the pin names is rewritten.
                yield "upgrade rewrites the pinned file", VIOLATED
            else:
                placed = f"fix-issue.{new}.toml"
                if placed not in fs:
                    yield "upgrade places a file of its own", (pin, freeze({**fs, placed: new}))
        for f, c in fs.items():
            if f != pin and isinstance(c, int):
                yield f"person promotes {f}", (f, freeze(fs))

    def invariant(s):
        if s == VIOLATED:
            return "the pinned file's content changed under the pin"
        pin, fs_t = s
        if pin not in dict(fs_t):
            return "the pin names a file that is gone"

    return check(initial, actions, invariant)


if __name__ == "__main__":
    ok = report("overwrite safety", overwrite())
    ok &= not report("overwriting in place (expect a lost customization)", overwrite(old=True))
    ok &= report("pin in use", pin_in_use())
    ok &= not report("in-place replacement (expect a changed pin)", pin_in_use(old=True))
    sys.exit(0 if ok else 1)
