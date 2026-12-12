"""M8: a lock file is free once its holder let go (cpt_client::files::Locked, used by
platform::lock_file / try_lock_file, device, capture and projects/voice).

flock belongs to the open file: it is let go by LOCK_UN on any copy, or when the last copy
is closed. A process that starts a program on another thread gives the child a copy of every
open file from the fork to the exec (close-on-exec).

Holder:   try_lock -> work -> let go (then "gone").
Starter:  fork (the child copies the holder's file if it is open) -> exec (the copy closes),
          up to twice.
Taker:    try_lock on an open file of its own, at any moment; it notes whether the holder was
          still at work.

Invariants: I1 the taker and the holder never hold the lock at once; I2 the taker is refused
only while the holder is at work.
Known bad: `unlock=False` lets go by closing the file alone (the code before the guard).
"""
import sys
from explore import check, report

STARTS = 2


def model(unlock):
    # state: (holder, lock: None | "holder" | "taker", child_has_copy, child, starts, taker)
    init = ("start", None, False, "none", 0, "start")

    def actions(s):
        holder, lock, copy, child, starts, taker = s
        out = []
        if holder == "start":
            if lock is None:
                out.append(("holder: try_lock: ok", ("work", "holder", copy, child, starts, taker)))
            else:
                out.append(("holder: try_lock: busy", ("gone", lock, copy, child, starts, taker)))
        elif holder == "work":
            if unlock:
                out.append(("holder: unlock", ("close", None, copy, child, starts, taker)))
            else:
                kept = lock if copy else None
                out.append(("holder: close the file", ("gone", kept, copy, child, starts, taker)))
        elif holder == "close":
            out.append(("holder: close the file", ("gone", lock, copy, child, starts, taker)))
        if child == "none" and starts < STARTS:
            has = holder in ("work", "close")
            out.append(("starter: fork" + (" (copies the lock's file)" if has else ""), (holder, lock, has, "forked", starts + 1, taker)))
        elif child == "forked":
            # The last copy of the holder's file closes: the OS lets go of the holder's lock.
            last = copy and holder == "gone" and lock == "holder"
            out.append(("starter: exec", (holder, None if last else lock, False, "none", starts, taker)))
        if taker == "start":
            if lock is None:
                out.append(("taker: try_lock: ok", (holder, "taker", copy, child, starts, "has")))
            else:
                why = "refused" if holder == "work" else "refused for no reason"
                out.append((f"taker: try_lock: busy (holder: {holder})", (holder, lock, copy, child, starts, why)))
        elif taker == "has":
            out.append(("taker: let go", (holder, None, copy, child, starts, "done")))
        return out

    def invariant(s):
        holder, _, _, _, _, taker = s
        if holder == "work" and taker == "has":
            return "I1: both hold the lock"
        if taker == "refused for no reason":
            return "I2: refused though the holder let go"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("M8 lock guard: a lock is free once its holder let go")
    ok &= not report("let go by closing the file alone (expect a counterexample)", check(*model(unlock=False)))
    ok &= report("the guard unlocks, then closes", check(*model(unlock=True)))
    sys.exit(0 if ok else 1)
