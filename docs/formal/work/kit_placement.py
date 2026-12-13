"""One private folder survives a detach, restore or overlapping operator write.

Code: src/kit/lifecycle.rs relocate, src/cli/matters.rs kit_cmd, src/ext.rs config_put
Property: A kit cannot have both an active and a detached folder. A planned
move either leaves the source or moves it whole. A writer cannot recreate
a private file in a detached kit.
Result: All 10 serialized states pass. Both counterexamples take four steps. With the previous unconditional creation
of parent folders by config_put, a write after detach creates both copies.

One shared config and state directory. An atomic directory rename is one step.
Direct administrator edits, concurrent readers, storage damage and writes
outside the CLI are not modelled. A planned move with no completion record
can be reconciled by looking for its one remaining folder.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report


def model(old=False, unlocked=False):
    # Active and detached contents, pending move, checked operator write.
    initial = ("original", None, None, False)

    def actions(s):
        active, detached, move, write = s
        if move is None and (not write or unlocked):
            if active and not detached:
                yield "plan detach", (active, detached, "detach", write)
            if detached and not active:
                yield "plan reattach", (active, detached, "reattach", write)
        if move:
            yield "abort before rename", (active, detached, None, write)
            if move == "detach":
                yield "rename out", (None, active, None, write)
            if move == "reattach":
                yield "rename back", (detached, None, None, write)
        if not write and (old or not detached) and (unlocked or not move):
            yield "check config write", (active, detached, move, True)
        if write:
            yield "write private file", ("edited", detached, move, False)

    def invariant(s):
        if bool(s[0]) == bool(s[1]):
            return "expected exactly one folder"

    return check(initial, actions, invariant)


if __name__ == "__main__":
    ok = report("serialized placement", model())
    ok &= not report("old writer (expect two folders)", model(old=True))
    ok &= not report("unlocked check (expect two folders)", model(unlocked=True))
    sys.exit(0 if ok else 1)
