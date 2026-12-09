"""A2: readers of the log that take no lock, while a seal and appends go on (src/audit.rs,
src/index.rs, src/mcp_bridge.rs).

Files are inodes; names point at them. rename keeps the inode (a reader that opened it
reads on); an append after a seal creates a new inode under audit.jsonl.

Writers, each step one system call, under the log's lock (audit::seal, audit::append):
  S  lock; write the seal line (+sync); [may crash here]; rename(audit.jsonl, seg-...); unlock
  A  twice: lock; open(audit.jsonl, create); write one whole line (+sync); unlock
A seal cut short (S crashes after its seal line) is mended by the next append's heal.

Readers (one per run of the model):
  verify_open  audit::verify_open as `cpt run` calls it before a launch: seals(); open the
               open segment; read it and check it chains from open_start(seals).
               fixed: on an error, take the log's lock, heal, and check again (one locked
               section: nobody else writes under it).
  catch_up     index.rs catch_up from an empty index (pos.lines 0, as on a new index or a
               rebuild): seals(); segment_file(0) (stat/first line of the open file); open
               it; read lines, each must be the next seq. A first line that does not follow
               with pos.lines == 0 is an error ("fails verification; fix it").
               fixed: a first line whose seq is not pos.lines is another segment than the one
               asked for (the log moved on meanwhile): Ok(false), and the index is read
               again from fresh seals (bring_up and build try up to three times).
  bridge       mcp_bridge.rs Policy::scan, which counts the bridge rows: metadata(audit.jsonl)
               len; len < offset -> offset 0; len == offset -> nothing new; open; read from
               offset. Scans: two while the writers run, one after they end.
               a possible fix (not made, see README): the scan remembers the seq of the first
               line of the segment it reads; when audit.jsonl is gone or starts elsewhere, it
               reads the rest of the segment it was reading (audit::segment_file) and then
               the new one from 0.

Properties (the log is never tampered with here):
  verify_open and catch_up never report a broken log (no false alarm; a launch refused or
  a hook failing with "fix the log" on an intact log);
  the bridge counts every line exactly once by its last scan (an under-count lets a Cedar
  forbid on session_calls / day_same pass a call it should refuse).
Lines stand for byte ranges: one line = one unit of offset.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

READER_END = ("ok", "ERR")


def model(reader, fixed, crash=False):
    # state: (lock, names(open inode|None, seg inode|None), inodes, sealed(bool), S pc, A pc,
    #         A lines left, reader pc, reader locals)
    # inode 0 holds seq 0,1; the seal (if made) covers what audit.jsonl holds then.
    init = (None, (0, None), ((0, 1),), None, "lock", "lock", 2, "r0", ())

    def all_lines(names, inodes):
        return sorted(x for i in {names[0], names[1]} - {None} for x in inodes[i])

    def actions(st):
        lock, names, inodes, seal, spc, apc, left, rpc, rl = st
        out = []

        def put(label, **kw):
            d = dict(lock=lock, names=names, inodes=inodes, seal=seal, spc=spc, apc=apc, left=left, rpc=rpc, rl=rl)
            d.update(kw)
            out.append((label, (d["lock"], d["names"], d["inodes"], d["seal"], d["spc"], d["apc"], d["left"], d["rpc"], d["rl"])))

        def heal(names, seal):
            # audit::heal under the lock: a seal whose segment is not moved yet is moved now
            if seal is not None and names[1] is None and names[0] is not None and inodes[names[0]][:1] == (seal[0],):
                return (None, names[0])
            return names

        # the sealer
        if spc == "lock" and lock is None:
            put("S: lock", lock="S", spc="seal", names=heal(names, seal))
        elif spc == "seal":
            o = inodes[names[0]] if names[0] is not None else ()
            if not o:
                put("S: nothing to seal", lock=None, spc="done")
            else:
                put(f"S: write the seal line ({o[0]}..{o[-1]})", seal=(o[0], o[-1]), spc="rename")
        elif spc == "rename":
            put("S: rename audit.jsonl to seg-...", names=(None, names[0]), lock=None, spc="done")
            if crash:
                put("S: crash after the seal line", lock=None, spc="done")
        # the appender
        if apc == "lock" and left and lock is None:
            put("A: lock (heal)", lock="A", apc="open", names=heal(names, seal))
        elif apc == "open":
            if names[0] is None:
                put("A: open creates a new audit.jsonl", names=(len(inodes), names[1]), inodes=inodes + ((),), apc="write")
            else:
                put("A: open audit.jsonl", apc="write")
        elif apc == "write":
            n = len(all_lines(names, inodes))
            i = names[0]
            ino = inodes[:i] + (inodes[i] + (n,),) + inodes[i + 1:]
            put(f"A: write seq {n}, unlock", inodes=ino, lock=None, apc="lock", left=left - 1)

        writers_done = spc == "done" and left == 0 and apc == "lock"
        start = (seal[1] + 1) if (seal and names[1] is not None) else 0  # open_start, as seen

        if reader == "verify_open":
            if rpc == "r0":
                put("R: seals()", rpc="r1", rl=(seal,))
            elif rpc == "r1":
                put("R: open audit.jsonl", rpc="r2", rl=rl + (names[0],))
            elif rpc == "r2":
                snap, ino = rl
                exp = snap[1] + 1 if snap else 0
                lines = inodes[ino] if ino is not None else ()
                good = all(x == exp + j for j, x in enumerate(lines))
                if good:
                    put(f"R: read {lines}, chains from {exp}", rpc="ok")
                elif fixed:
                    put(f"R: read {lines}, not from {exp}: check again under the lock", rpc="r3")
                else:
                    put(f"R: read {lines}, expected seq {exp}", rpc="ERR")
            elif rpc == "r3" and lock is None:
                n2 = heal(names, seal)
                exp = seal[1] + 1 if seal else 0
                o = inodes[n2[0]] if n2[0] is not None else ()
                put(f"R: under the lock, heal and read {o}", names=n2, rpc="ok" if all(x == exp + j for j, x in enumerate(o)) else "ERR")
        elif reader == "catch_up":
            # rl: (snap, seg_first, path_inode, lines_read, retried)
            if rpc == "r0":
                put("R: seals()", rpc="r1", rl=(seal, 0, None, 0, rl[4] if rl else 0))
            elif rpc == "r1":
                snap, segf, _, got, retried = rl
                if snap and snap[0] == segf:  # a sealed segment: its file, or the open one while it moves
                    if names[1] is not None:
                        path = ("seg",)
                    elif names[0] is not None and inodes[names[0]][:1] == (segf,):
                        path = ("open",)
                    else:
                        path = None
                else:
                    o = names[0]
                    if (snap[1] + 1 if snap else 0) != segf:
                        path = None
                    elif o is not None and inodes[o]:
                        path = ("open",) if inodes[o][0] == segf else None
                    else:
                        path = ("open",)
                if path is None:
                    put("R: segment_file: none", rpc="ok")
                else:
                    put(f"R: segment_file -> {path[0]}", rpc="r2", rl=rl[:2] + (path[0],) + rl[3:])
            elif rpc == "r2":
                snap, segf, path, got, retried = rl
                ino = names[0] if path == "open" else names[1]
                if ino is None:
                    put("R: open: not found", rpc="ok")
                else:
                    put("R: open", rpc="r3", rl=(snap, segf, ino, got, retried))
            elif rpc == "r3":
                snap, segf, ino, got, retried = rl
                lines = inodes[ino]
                if lines and lines[0] != got:
                    if fixed and retried < 2:
                        put(f"R: first line {lines[0]} is not {got}: Ok(false), read again", rpc="r0", rl=(None, 0, None, 0, retried + 1))
                    else:
                        put(f"R: first line {lines[0]} is not {got} -> 'fails verification'", rpc="ERR")
                    return out
                got = got + len(lines)
                if snap and snap[0] == segf and got == snap[1] + 1:
                    put(f"R: read {lines}, on to the next segment", rpc="r1", rl=(snap, got, None, got, retried))
                else:
                    put(f"R: read {lines}", rpc="ok")
        elif reader == "bridge":
            # rl: (offset, first, counted, scans_left, in_scan_locals)
            if not rl:
                rl = (2, 0, (0, 1), 3, ())
                st = st[:8] + (rl,)
            off, first, counted, scans, cur = rl
            if rpc == "r0" and scans and (scans > 1 or writers_done):
                if fixed:
                    put("R: scan: open audit.jsonl", rpc="f1", rl=(off, first, counted, scans, (names[0],)))
                else:
                    ino = names[0]
                    ln = len(inodes[ino]) if ino is not None else None
                    if ln is None:
                        put("R: scan: metadata fails -> call refused", rpc="r0", rl=(off, first, counted, scans - 1, ()))
                    elif ln == off:
                        put("R: scan: nothing new", rpc="r0", rl=(off, first, counted, scans - 1, ()))
                    else:
                        put(f"R: scan: metadata len {ln}", rpc="r1", rl=(0 if ln < off else off, first, counted, scans, ()))
            elif rpc == "r1":
                put("R: scan: open audit.jsonl", rpc="r2", rl=(off, first, counted, scans, (names[0],)))
            elif rpc == "r2":
                ino = cur[0]
                lines = inodes[ino] if ino is not None else ()
                put(f"R: scan: read {lines[off:]} from offset {off}", rpc="r0", rl=(len(lines), first, counted + tuple(lines[off:]), scans - 1, ()))
            elif rpc == "f1":
                ino = cur[0]
                lines = inodes[ino] if ino is not None else ()
                if lines and lines[0] == first:
                    put(f"R: scan: same segment, read {lines[off:]}", rpc="r0", rl=(len(lines), first, counted + tuple(lines[off:]), scans - 1, ()))
                else:
                    # the segment it was reading was sealed: the rest of it, then the new one
                    old = inodes[0] if first == 0 else ()
                    nf = lines[0] if lines else (old[-1] + 1 if old else first)
                    put(f"R: scan: segment changed: rest {old[off:]}, then {lines}", rpc="r0",
                        rl=(len(lines), nf, counted + tuple(old[off:]) + tuple(lines), scans - 1, ()))
            if rpc == "r0" and scans == 0:
                pass
        return out

    def invariant(st):
        lock, names, inodes, seal, spc, apc, left, rpc, rl = st
        if rpc == "ERR":
            return f"{reader}: reports a broken log on an intact one"
        if reader == "bridge" and rl:
            off, first, counted, scans, cur = rl
            if len(set(counted)) != len(counted):
                return f"bridge: a line counted twice: {counted}"
            if scans == 0:
                every = tuple(sorted(x for ino in inodes for x in ino))
                if tuple(sorted(counted)) != every:
                    return f"bridge: counted {sorted(counted)} of {list(every)}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A2 readers without the lock, against a seal and appends")
    ok &= not report("verify_open before the fix (expect a false alarm)", check(*model("verify_open", False)))
    ok &= not report("verify_open before the fix, a seal cut short (expect a false alarm)", check(*model("verify_open", False, crash=True)))
    ok &= report("verify_open as fixed", check(*model("verify_open", True, crash=True)))
    ok &= not report("index catch_up before the fix (expect 'fails verification')", check(*model("catch_up", False)))
    ok &= report("index catch_up as fixed", check(*model("catch_up", True, crash=True)))
    ok &= not report("bridge scan as merged (expect missed rows: reported, not fixed)", check(*model("bridge", False)))
    ok &= report("bridge scan, a possible fix", check(*model("bridge", True, crash=True)))
    sys.exit(0 if ok else 1)
