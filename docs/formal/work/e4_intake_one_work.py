"""E4: one item's content opens one Work per recipe, even when a poll fails half way
(src/intake.rs: land_with, Works, Ledger; src/work.rs: open_record; src/classify.rs).

Every landing runs under the intake lock (src/intake.rs `lock`/`lock_wait`): polls (a watcher,
a schedule, a classifier's decision) never overlap. So one poll at a time; what varies is
where a poll stops. For an item with content hash h, and one recipe, a poll does:
  ledger   item seen with hash h (Ledger.seen)? -> nothing to do
  key      the recipe's key "<recipe>@<v>:<source>:<sid>:<h>" in Works? -> skip opening
  open     work::open_from: under the work lock, append the "open" row          (one step)
           fixed: a Work of the same recipe, item and item_sha256 there already -> its id
  save     Works.save (write a temp file, rename)                               (one step)
  see      Ledger.save: the item is seen
A poll may stop after any step: the process dies, or a save fails (a full disk) and the item
is tried again on the next poll (Ledger.failed, up to TRIES).

Invariant:
  O1 at most one Work for (recipe, item, h)
`old=True`: open_record did not look for the item's Work (works carried no item_sha256).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

POLLS = 3


def model(old=False):
    # state: (seen, key_saved, works(count), polls_left, pc)
    init = (False, False, 0, POLLS, "idle")

    def actions(s):
        seen, key, works, left, pc = s
        out = []

        def go(pc2, *, seen=seen, key=key, works=works, left=left, label):
            out.append((label, (seen, key, works, left, pc2)))

        if pc == "idle":
            if left > 0:
                go("ledger", left=left - 1, label="a poll starts (under the intake lock)")
            return out
        if pc == "ledger":
            if seen:
                go("idle", label="ledger: seen, nothing")
            else:
                go("key", label="ledger: new or changed")
        elif pc == "key":
            if key:
                go("see", label="Works: key there, skip opening")
            else:
                go("open", label="Works: no key")
        elif pc == "open":
            if works and not old:
                go("save", label="open_record: this item's Work is there: its id")
            else:
                go("save", works=works + 1, label=f"open_record: append open (w{works + 1})")
        elif pc == "save":
            go("see", key=True, label="Works.save")
        elif pc == "see":
            go("idle", seen=True, label="Ledger.save: seen")
        if pc in ("key", "open", "save", "see"):
            go("idle", label="the poll stops here (dies, or a save fails)")
        return out

    def invariant(s):
        return f"O1: {s[2]} Works for one item's content" if s[2] > 1 else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E4 one Work per recipe and item content")
    ok &= not report("before the fix (expect: a poll that stops after open opens a second)", check(*model(old=True)))
    ok &= report("as fixed: O1", check(*model()))
    sys.exit(0 if ok else 1)
