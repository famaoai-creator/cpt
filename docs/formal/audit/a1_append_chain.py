"""A1: appends, a seal and a crash on the hash-chained log (src/audit.rs).

append (audit::append), one step per system call:
  lock        lock(.cpt/audit.lock)                      (flock; waits)
  heal_seals  heal: a seal line cut short is cut off      (set_len on seals.jsonl)
  heal_move   heal: the last seal's segment not moved yet and the open file starts at its
              first line -> its length must be the sealed one, then rename(open, seg-...)
  tail        open(audit.jsonl, create|append) and read its last line (last_line)
  mend_cut    torn end: keep it aside, set_len(whole)    (Tail::Torn)
  mend_note   write the "recovered" line                 (write_line)
  write       write_all(own line)
  sync        sync_data; return Ok(hash); the lock drops
seal (audit::seal, min_bytes 0): lock, heal_seals, heal_move, verify the open segment
  (verify_file), write the seal line to seals.jsonl + sync_data, rename(open, seg-...).

A process may crash once anywhere: between two steps (the step not done) or in the
middle of a write (the file then ends in the middle of a line). A crash drops the lock.
A3 is a later append that starts once the others have ended (or crashed).

Lines are (seq, prev, hash); verify() is audit::verify: seals follow each other, each kept
segment chains from its seal's prev to its head with its length, the open segment chains
from the last seal (open_start), and a log ending in the middle of a line is an error.

Invariants (every reachable state):
  I1 no fork, no gap: the whole lines of all files have distinct seq 0..n-1, each prev is
     the hash of the line before
  I2 no lost row: every append that returned Ok has its line in a file
  I3 the later append heals: when every process has ended and A3 did not crash, verify()
     accepts the log
Known-bad variants: `nolock` (append without the lock), `move_first` (seal renames the
open segment before it writes the seal line).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

APPENDERS = ("A1", "A2", "A3")
PROCS = APPENDERS + ("S",)
END = ("done", "crashed", "err")
INIT_LINES = ((0, "G", "g0"), (1, "g0", "g1"))


def open_start(seals):
    return (seals[-1][1] + 1, seals[-1][3]) if seals else (0, "G")


def chain_ok(lines, seq, prev):
    for s, p, h in lines:
        if s != seq or p != prev:
            return None
        seq, prev = seq + 1, h
    return seq, prev


def verify(st):
    _, open_, torn, seals, _, segs = st[:6]
    segd = dict(segs)
    for first, last, prev, head, n in seals:
        if first in segd:
            lines = segd[first]
            if len(lines) != n or chain_ok(lines, first, prev) != (last + 1, head):
                return "a sealed segment does not match its seal"
    if torn:
        return "the log ends in the middle of a line"
    if open_ and chain_ok(open_, *open_start(seals)) is None:
        return "the open segment does not chain from the last seal"
    return None


def model(nolock=False, move_first=False):
    # state: (lock, open, torn, seals, seal_torn, segs, pcs, locals, committed, crashed)
    init = (None, INIT_LINES, False, (), False, (), tuple("lock" for _ in PROCS), tuple(() for _ in PROCS), frozenset(), False)

    def actions(st):
        lock, open_, torn, seals, seal_torn, segs, pcs, locs, committed, crashed = st
        out = []
        for k, p in enumerate(PROCS):
            pc, loc = pcs[k], locs[k]
            if pc in END:
                continue
            if p == "A3" and any(pcs[j] not in END for j, q in enumerate(PROCS) if q != "A3"):
                continue

            def go(npc, nloc=loc, *, lock=lock, open_=open_, torn=torn, seals=seals, seal_torn=seal_torn, segs=segs, committed=committed, crashed=crashed, label):
                pcs2 = pcs[:k] + (npc,) + pcs[k + 1:]
                locs2 = locs[:k] + (nloc,) + locs[k + 1:]
                out.append((f"{p}: {label}", (lock, open_, torn, seals, seal_torn, segs, pcs2, locs2, committed, crashed)))

            mine = lock == p
            free = None if mine else lock
            # a crash between steps (the lock drops), or in the middle of a write
            if not crashed and pc != "lock":
                go("crashed", lock=free, crashed=True, label=f"crash before {pc}")
                if pc in ("write", "mend_note"):
                    go("crashed", lock=free, torn=True, crashed=True, label=f"crash in the middle of {pc}")
                if pc == "write_seal":
                    go("crashed", lock=free, seal_torn=True, crashed=True, label="crash in the middle of the seal line")
            if pc == "lock":
                if p != "S" and nolock:
                    go("heal_seals", label="no lock")
                elif lock is None:
                    go("heal_seals", lock=p, label="lock")
            elif pc == "heal_seals":
                go("heal_move", seal_torn=False, label="heal: cut a torn seal line" if seal_torn else "heal: seals whole")
            elif pc == "heal_move":
                nxt = "tail" if p != "S" else "verify"
                s = seals[-1] if seals else None
                if s and s[0] not in dict(segs) and open_ and open_[0][0] == s[0]:
                    if len(open_) != s[4] or torn:
                        go("err", lock=free, label="heal: open is not the sealed length -> error")
                    else:
                        go(nxt, open_=None, segs=segs + ((s[0], open_),), label="heal: rename the sealed segment")
                else:
                    go(nxt, label="heal: nothing to move")
            elif pc == "tail":
                o = open_ if open_ is not None else ()
                whole = (o[-1][0] + 1, o[-1][2]) if o else open_start(seals)
                go("mend_cut" if torn else "write", whole, open_=o, label="read the last line" + (" (torn)" if torn else ""))
            elif pc == "mend_cut":
                go("mend_note", loc, torn=False, label="keep the torn end aside, cut back")
            elif pc == "mend_note":
                seq, prev = loc
                h = f"r{p}"
                go("write", (seq + 1, h), open_=open_ + ((seq, prev, h),), label=f"write recovered seq {seq}")
            elif pc == "write":
                seq, prev = loc
                if open_ is None:  # appended to a file renamed away meanwhile (nolock): the new name
                    o = ()
                else:
                    o = open_
                go("sync", loc, open_=o + ((seq, prev, p),), label=f"write seq {seq}")
            elif pc == "sync":
                go("done", lock=free, committed=committed | {p}, label="sync, Ok")
            # the sealer
            elif pc == "verify":
                start = open_start(seals)
                if not open_:
                    go("done", lock=free, label="nothing to seal")
                elif torn or chain_ok(open_, *start) is None:
                    go("err", lock=free, label="open segment does not verify")
                else:
                    last, head = chain_ok(open_, *start)
                    seal = (start[0], last - 1, start[1], head, len(open_))
                    go("rename" if move_first else "write_seal", seal, label="verify the open segment")
            elif pc == "write_seal":
                go("done" if move_first else "rename", loc, seals=seals + (loc,), lock=free if move_first else lock, label="write the seal line")
            elif pc == "rename" and open_ is None:
                go("err", lock=free, label="rename: no open segment (ENOENT)")
            elif pc == "rename":
                go("write_seal" if move_first else "done", loc, open_=None, segs=segs + ((loc[0], open_),), lock=lock if move_first else free, label="rename the open segment")
        return out

    def invariant(st):
        lock, open_, torn, seals, seal_torn, segs, pcs, locs, committed, crashed = st
        lines = [l for _, ls in segs for l in ls] + list(open_ or ())
        seqs = [l[0] for l in lines]
        if len(set(seqs)) != len(seqs):
            return f"I1: two lines with the same seq (fork): {sorted(seqs)}"
        by = dict((l[0], l) for l in lines)
        prev = "G"
        for i in range(len(lines)):
            if i not in by or by[i][1] != prev:
                return f"I1: the chain breaks at seq {i}"
            prev = by[i][2]
        hashes = {l[2] for l in lines}
        if not committed <= hashes:
            return f"I2: rows returned Ok but gone: {sorted(committed - hashes)}"
        a3 = PROCS.index("A3")
        if all(pc in END for pc in pcs) and pcs[a3] != "crashed":
            why = verify(st)
            if why:
                return f"I3: after the later append, verify fails: {why}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A1 audit append: two appenders and a sealer, one crash anywhere, then a later append")
    ok &= not report("append without the lock (expect a fork)", check(*model(nolock=True)))
    ok &= not report("seal renames before its seal line (expect a fork after a crash)", check(*model(move_first=True)))
    ok &= report("as merged: I1-I3", check(*model()))
    sys.exit(0 if ok else 1)
