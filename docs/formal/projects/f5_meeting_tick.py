"""F5: concurrent meeting ticks (projects/playground/src/meeting_tick.rs) do not record,
screenshot or open a memo Work twice. Transcription is M1 (docs/formal/m1_transcript_lock.py).

Two ticks run at once (a schedule and a person's `cpt-playground meeting-tick`, or two
schedules); each asks cpt for the same meeting slot.

(a) Recording, `cpt capture-audio capture` (src/capture.rs `run`: `Session::device_lock`, then
    `Session::segment` and `Segment::start`):
    lock:    open + try_lock `capture.lock` (busy: answer busy);
    present: the slot's file exists? (`already-present`);
    record:  the audit's start line, then the device writes the slot's file;
    release: the process ends (the lock goes with it).
(b) Screenshot, `cpt capture-audio screen` (`screen`): the same shape with `screen.lock`, the
    audit's rows for the slot (`screen_history`: `already-taken`) and the slot's file.
(c) Memo (`Memo::submit` -> Voice `capture::memo` -> `cpt work open --ref`):
    get:     the Store receipt for the occurrence (none: go on);
    file:    `persist_noclobber` of `<id>-<start>-memo.md` (an atomic create; if it exists, its
             hash must be this memo's: the same evidence gives the same text);
    open:    `work::open_record` under `work.lock`: a Work with this source reference is
             returned, else a new one is appended;
    cas:     the receipt, `cas(key, receipt, 0)`.

Invariant: at most one recording / one screenshot of a slot; at most one Work per meeting.
Known-bad: (a)/(b) the existence check before the lock; (c) `open_record` without the lookup
by source reference.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TICKS = ("T1", "T2")


def slot_model(check_first):
    """(a) and (b): lock, check, record, release; `check_first` checks before the lock."""
    order = ("present", "lock", "record", "release") if check_first else ("lock", "present", "record", "release")
    # state: (lock_owner, done_count, pcs)
    init = (None, 0, (order[0],) * len(TICKS))

    def actions(s):
        owner, done, pcs = s
        out = []
        for k, t in enumerate(TICKS):
            pc = pcs[k]

            def go(new_pc, label, owner=owner, done=done):
                out.append((f"{t}: {label}", (owner, done, pcs[:k] + (new_pc,) + pcs[k + 1:])))

            nxt = lambda step: order[order.index(step) + 1]  # noqa: E731
            if pc == "lock":
                if owner is None:
                    go(nxt("lock"), "try_lock: ok", owner=t)
                else:
                    go("end", "try_lock: busy")
            elif pc == "present":
                if done:
                    go("end", "the slot is already there")
                else:
                    go(nxt("present"), "the slot is not there yet")
            elif pc == "record":
                go("release", "start line, device writes the slot", done=done + 1)
            elif pc == "release":
                go("end", "process ends, lock let go", owner=None if owner == t else owner)
        return out

    def invariant(s):
        return f"the slot was taken {s[1]} times" if s[1] > 1 else None

    return init, actions, invariant


def memo_model(lookup=True):
    # state: (receipt, memo_file, works, lock_owner, pcs)
    init = (False, False, 0, None, ("get",) * len(TICKS))

    def actions(s):
        receipt, mfile, works, owner, pcs = s
        out = []
        for k, t in enumerate(TICKS):
            pc = pcs[k]

            def go(new_pc, label, receipt=receipt, mfile=mfile, works=works, owner=owner):
                out.append((f"{t}: {label}", (receipt, mfile, works, owner, pcs[:k] + (new_pc,) + pcs[k + 1:])))

            if pc == "get":
                go("end" if receipt else "file", "receipt there: already-submitted" if receipt else "no receipt")
            elif pc == "file":
                go("lock", "memo file exists, same hash" if mfile else "persist_noclobber creates the memo file", mfile=True)
            elif pc == "lock":
                if owner is None:
                    go("open", "lock work.lock", owner=t)
            elif pc == "open":
                if lookup and works:
                    go("unlock", "a Work has this source reference: returned")
                else:
                    go("unlock", "append a new Work", works=works + 1)
            elif pc == "unlock":
                go("cas", "unlock work.lock", owner=None)
            elif pc == "cas":
                go("end", "cas receipt" if not receipt else "cas lost; receipt equal", receipt=True)
        return out

    def invariant(s):
        return f"{s[2]} Works for one meeting" if s[2] > 1 else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F5 meeting ticks at once: one recording, one screenshot, one memo Work")
    ok &= report("(a)/(b) recording or screenshot of a slot: lock, then check", check(*slot_model(check_first=False)))
    ok &= not report("(a)/(b) the check before the lock (expect a counterexample)", check(*slot_model(check_first=True)))
    ok &= report("(c) memo: Work found by its source reference under work.lock", check(*memo_model(lookup=True)))
    ok &= not report("(c) without the lookup by source reference (expect a counterexample)", check(*memo_model(lookup=False)))
    sys.exit(0 if ok else 1)
