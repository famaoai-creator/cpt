"""M1: one transcript run per meeting at a time (projects/voice/src/meeting_transcript.rs).

Run (transcribe):  open(path, create) -> fd; try_lock(fd): busy -> "busy"; ok -> transcribe.
Expire:            for an old *-transcript.lock: open(path) -> fd; try_lock(fd): busy -> skip;
                   ok -> remove_file(path) (unlink), then drop fd (release).
flock is per inode: a lock on an unlinked inode excludes nobody who opens the path anew.

Invariant: at most one run transcribes at a time.
`fixed=True` adds, on both sides, the check after locking that the path still names the inode
locked: a run that finds it does not is busy; an expire that finds it does not removes nothing.
`run_only=True` adds it to the run alone (the obvious fix, which is not enough).
"""
import sys
from explore import check, report

RUNS = ("A", "B")
EXPIRES = ("E1", "E2")  # two expire passes (ticks may call it more than once)


def model(fixed, run_only=False):
    # state: (path_inode, next_inode, locks(frozenset of (inode, owner)), pcs(tuple), fds(tuple))
    procs = RUNS + EXPIRES
    init = (1, 2, frozenset(), tuple("start" for _ in procs), tuple(0 for _ in procs))

    def owner(locks, inode):
        return next((o for i, o in locks if i == inode), None)

    def actions(s):
        path, nxt, locks, pcs, fds = s
        out = []
        for k, p in enumerate(procs):
            pc, fd = pcs[k], fds[k]

            def go(new_pc, *, path=path, nxt=nxt, locks=locks, fd=fd, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1 :]
                fds2 = fds[:k] + (fd,) + fds[k + 1 :]
                out.append((f"{p}: {label}", (path, nxt, locks, pcs2, fds2)))

            if p in RUNS:
                if pc == "start":
                    if path:
                        go("lock", fd=path, label=f"open lock file (inode {path})")
                    else:
                        go("lock", path=nxt, nxt=nxt + 1, fd=nxt, label=f"create lock file (inode {nxt})")
                elif pc == "lock":
                    if owner(locks, fd) is None:
                        go("verify" if fixed or run_only else "run", locks=locks | {(fd, p)}, label=f"try_lock inode {fd}: ok")
                    else:
                        go("done", fd=0, label=f"try_lock inode {fd}: busy")
                elif pc == "verify":
                    if path == fd:
                        go("run", label=f"path still names inode {fd}: transcribe")
                    else:
                        go("done", locks=locks - {(fd, p)}, fd=0, label=f"path no longer names inode {fd}: let go, busy")
                elif pc == "run":
                    go("done", locks=locks - {(fd, p)}, fd=0, label="transcribed, let go")
            else:
                if pc == "start":
                    if path:
                        go("lock", fd=path, label=f"old lock file found (inode {path})")
                    else:
                        go("done", label="no lock file")
                elif pc == "lock":
                    if owner(locks, fd) is None:
                        go("unlink", locks=locks | {(fd, p)}, label=f"try_lock inode {fd}: ok")
                    else:
                        go("done", fd=0, label=f"try_lock inode {fd}: busy, skip")
                elif pc == "unlink" and fixed:
                    # stat(path) and remove_file(path) are two system calls: two steps.
                    if path != fd:
                        go("release", label=f"path no longer names inode {fd}: remove nothing")
                    else:
                        go("unlink!", label=f"path still names inode {fd}")
                elif pc in ("unlink", "unlink!"):
                    go("release", path=0, label=f"remove_file(path) (inode {path})")
                elif pc == "release":
                    go("done", locks=locks - {(fd, p)}, fd=0, label="drop fd")
        return out

    def invariant(s):
        _, _, _, pcs, _ = s
        running = [p for p, pc in zip(procs, pcs) if p in RUNS and pc == "run"]
        return f"two runs transcribe at once: {running}" if len(running) > 1 else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("M1 transcript lock: one run per meeting at a time")
    ok &= not report("before the fix (expect a counterexample)", check(*model(fixed=False)))
    ok &= not report("inode check in the run only (expect a counterexample)", check(*model(fixed=False, run_only=True)))
    ok &= report("with the fix: inode check in the run and in expire", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
