"""A5: tagging what a shell command wrote (src/diff.rs settle), with a crash.

settle, one step per system call / locked section:
  lock     lock(<state>/snapshots/<run>.lock)         (one look per launch at a time)
  take     read the snapshot, look at the folder (take): what changed since
  append   audit::append one "write" row per set of tags, naming the changed files
  save     write the new snapshot (temporary file, then rename)
  unlock
Two settles of one launch (two shell commands ending together) and a writer W that
changes file f once, at any moment. A settle may crash once between two steps (the
lock drops); a later settle L runs after the others end.

Invariant: a change that a saved snapshot holds has a "write" row: the snapshot never
moves past a change the log has not tagged (else no later look tags it: the file would
leave the compartment's tags behind).
Known-bad variant: `save_first` (the snapshot saved before the rows are appended).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PROCS = ("S1", "S2", "L")


def model(save_first=False):
    steps = ("lock", "take", "save", "append", "unlock") if save_first else ("lock", "take", "append", "save", "unlock")
    # state: (lock, folder version, snapshot version, tagged versions, written, idx, taken, crashed)
    init = (None, 0, 0, frozenset(), False, (0, 0, 0), (None, None, None), False)

    def actions(st):
        lock, folder, snap, tagged, written, idx, taken, crashed = st
        out = []
        if not written:
            out.append(("W: change f", (lock, folder + 1, snap, tagged, True, idx, taken, crashed)))
        for k, p in enumerate(PROCS):
            i = idx[k]
            if i >= len(steps):
                continue
            if p == "L" and any(idx[j] < len(steps) for j in range(2)):
                continue

            def go(*, ni=i + 1, lock=lock, snap=snap, tagged=tagged, tk=taken[k], crashed=crashed, label):
                out.append((f"{p}: {label}", (lock, folder, snap, tagged, written, idx[:k] + (ni,) + idx[k + 1:], taken[:k] + (tk,) + taken[k + 1:], crashed)))

            step = steps[i]
            if not crashed and step != "lock" and p != "L":
                go(ni=len(steps), lock=None if lock == p else lock, crashed=True, label=f"crash before {step}")
            if step == "lock":
                if lock is None:
                    go(lock=p, label="lock")
            elif step == "take":
                go(tk=(snap, folder), label=f"take: snapshot v{snap}, folder v{folder}")
            elif step == "append":
                old, now = taken[k]
                go(tagged=tagged | (frozenset({now}) if now != old else frozenset()), label="append the write rows" if now != old else "nothing changed")
            elif step == "save":
                go(snap=taken[k][1], label=f"save snapshot v{taken[k][1]}")
            elif step == "unlock":
                go(lock=None, label="unlock")
        return out

    def invariant(st):
        lock, folder, snap, tagged, written, idx, taken, crashed = st
        if snap > 0 and snap not in tagged:
            return f"the snapshot holds change v{snap}, which no row tags"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A5 snapshot settle: rows before the snapshot moves on")
    ok &= not report("snapshot saved before the rows (expect an untagged change)", check(*model(save_first=True)))
    ok &= report("as merged", check(*model()))
    sys.exit(0 if ok else 1)
