"""F2: a file the console writes is never seen half-written or mixed
(projects/console/src/server.rs: `write_operator` for the operator's files, e.g.
ext/console.toml with its [[panel]]s; `save_settings` for console.toml).

Each write is `std::fs::write(tmp, text)` then `rename(tmp, path)`. `write_operator` runs on a
request thread under the console's *read* lock, so two requests run it at once; two console
processes run `save_settings` at once. Steps (one system call each):
  open:   open(tmp, O_CREAT|O_TRUNC) -> fd (the same inode when the name exists, emptied)
  write1, write2: the text in two write(2) calls at the fd's own offset (a large text)
  rename: rename(tmp, path); ENOENT when another rename took tmp first (the write fails)
A reader (cpt reading ext/console.toml, the console reading its settings) may read `path`
between any two steps.

Invariant: whatever is read at `path` is a whole text someone wrote (the old one, A's or B's).
`fixed=True`: each write uses a tmp name of its own, created new (`replace_file`).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

WRITERS = ("A", "B")
OLD = ("O1", "O2")
WHOLE = {OLD, ("A1", "A2"), ("B1", "B2")}


def model(fixed, reader=True):
    # state: (path_inode, names: tuple of (tmpname, inode), inodes: tuple of (inode, content),
    #         next_inode, pcs, fds, seen_bad)
    init = (1, (), ((1, OLD),), 2, ("open", "open"), (0, 0), None)

    def actions(s):
        path, names, inodes, nxt, pcs, fds, bad = s
        if bad:
            return []
        N, I = dict(names), dict(inodes)
        out = []
        for k, w in enumerate(WRITERS):
            pc, fd = pcs[k], fds[k]
            tmp = f"tmp-{w}" if fixed else "tmp"

            def go(new_pc, label, path=path, N=N, I=I, nxt=nxt, fd=fd):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                fds2 = fds[:k] + (fd,) + fds[k + 1:]
                out.append((f"{w}: {label}", (path, tuple(sorted(N.items())), tuple(sorted(I.items())), nxt, pcs2, fds2, None)))

            if pc == "open":
                if tmp in N:
                    if fixed:
                        go("done", "create_new: exists, fails")
                    else:
                        i = N[tmp]
                        go("write1", f"open {tmp} (inode {i}), truncate", I={**I, i: (None, None)}, fd=i)
                else:
                    go("write1", f"create {tmp} (inode {nxt})", N={**N, tmp: nxt}, I={**I, nxt: (None, None)}, nxt=nxt + 1, fd=nxt)
            elif pc in ("write1", "write2"):
                j = 0 if pc == "write1" else 1
                c = list(I[fd])
                c[j] = f"{w}{j + 1}"
                go("write2" if j == 0 else "rename", f"write part {j + 1} to inode {fd}", I={**I, fd: tuple(c)})
            elif pc == "rename":
                if tmp in N:
                    i = N[tmp]
                    N2 = {n: x for n, x in N.items() if n != tmp}
                    go("done", f"rename {tmp} (inode {i}) over the file", path=i, N=N2)
                else:
                    go("done", f"rename {tmp}: ENOENT (another write took it)")
        # The reader: one step, any time.
        content = I[path]
        if reader and content not in WHOLE:
            out.append((f"reader: reads {content}", (path, names, inodes, nxt, pcs, fds, content)))
        return out

    def invariant(s):
        bad = s[6]
        if bad:
            return f"a reader saw a half-written or mixed file: {bad}"
        path, _, inodes, _, pcs, _, _ = s
        if all(pc == "done" for pc in pcs) and dict(inodes)[path] not in WHOLE:
            return f"the file ends as no one wrote it: {dict(inodes)[path]}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F2 console writes: no half-written or mixed file at the path")
    ok &= not report("before the fix: one fixed tmp name (expect a counterexample)", check(*model(fixed=False)))
    ok &= not report("before the fix, no reader: what stays at the path (expect a counterexample)", check(*model(fixed=False, reader=False)))
    ok &= report("with the fix: a new tmp name per write", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
