"""C1: a file of compartment A is read where it was named, while A's session swaps links.

The person's cpt (outside the session's box) reads a file that A's session may change:
`work/<artifact>` (src/work.rs `open_artifact`, used by evidence, accept, share, channel and
act) and `knowledge/<note>` (src/knowledge.rs `promote`, `promote_skill`). The session writes
its own folder freely, so it may turn a folder on the path, or the file itself, into a
symlink to compartment B at any moment. It cannot write B, nor name B's files for a hard link
(the box closes B): B's file is just where a link may point.

Path: <A>/a/x. `a` is a real folder of A, or a link to a folder of B; `x` (in A's real `a`)
is A's file F, or a link to B's file G. B's folder holds a plain G under the same name.
Each system call of the reader is one step; the session's swap is one step (rename(2)).

Readers:
* promote (before): own() = canonicalize(path) under knowledge/ and lstat(path) not a link;
  then fs::read(path), which follows links.
* open_artifact (before): lstat(path) [plain file, id], canonicalize(path) == path,
  File::open(path) (follows links), fstat id == lstat id, canonicalize(path) == path again.
* open_artifact (fixed): the same checks, but the open walks the path from `/` with
  openat(O_NOFOLLOW) per component (O_DIRECTORY for folders, O_NONBLOCK for the last):
  a link anywhere on the path fails the open; a held folder fd no longer follows renames.
* promote (fixed): own() returns the canonical path it checked, and the note is read with
  the fixed open_artifact at that path.

Invariant: what the reader ends with (the bytes it copies to common or out/, or hashes)
is A's file F, never B's file G.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# Resolution of "<A>/a/x" through links, as the kernel does it.
def resolve(a, x):
    if a == "link":
        return "G"          # B/a/x: B's own plain file
    return "F" if x == "file" else "G"   # A/a/x, or A/a/x -> B's file


def model(reader):
    # state: (a, x, pc, seen_id, opened)
    init = ("real", "file", "start", None, None)

    def actions(s):
        a, x, pc, seen, opened = s
        out = []
        # A's session swaps at any time (rename of a prepared link or folder over the name).
        out.append(("session: swap folder a (%s -> %s)" % (a, "link" if a == "real" else "real"), ("link" if a == "real" else "real", x, pc, seen, opened)))
        out.append(("session: swap file x (%s -> %s)" % (x, "link" if x == "file" else "file"), (a, "link" if x == "file" else "file", pc, seen, opened)))
        canonical = a == "real" and x == "file"   # canonicalize(path) == path (and so under knowledge/)
        go = lambda pc2, label, seen2=seen, opened2=opened: out.append(("reader: " + label, (a, x, pc2, seen2, opened2)))
        if reader == "promote-before":
            if pc == "start":
                go("lstat", "own(): canonicalize under knowledge/: ok") if canonical else go("refused", "own(): canonicalize leaves knowledge/")
            elif pc == "lstat":
                # lstat follows `a` but not `x`
                go("read", "own(): lstat not a link: ok") if x == "file" or a == "link" else go("refused", "own(): it is a link")
            elif pc == "read":
                go("done", "fs::read(path) reads %s" % resolve(a, x), opened2=resolve(a, x))
        else:
            fixed = reader in ("open-fixed", "promote-fixed")
            if pc == "start":
                if a == "real" and x == "link":
                    go("refused", "lstat: a link")
                else:
                    go("canon", "lstat: plain file %s" % resolve(a, x), seen2=resolve(a, x))
            elif pc == "canon":
                go("open", "canonicalize == path") if canonical else go("refused", "canonicalize != path")
            elif pc == "open" and not fixed:
                go("fstat", "File::open(path) opens %s" % resolve(a, x), opened2=resolve(a, x))
            elif pc == "open":
                if a == "link":
                    go("refused", "openat(a, O_NOFOLLOW|O_DIRECTORY): ELOOP")
                else:
                    go("open-x", "openat(a, O_NOFOLLOW|O_DIRECTORY): A's folder fd")
            elif pc == "open-x":
                # The folder fd is A's real `a`, whatever the name `a` is now.
                if x == "link":
                    go("refused", "openat(fd, x, O_NOFOLLOW): ELOOP")
                else:
                    go("fstat", "openat(fd, x, O_NOFOLLOW) opens F", opened2="F")
            elif pc == "fstat":
                go("canon2", "fstat id == lstat id") if opened == seen else go("refused", "fstat id != lstat id")
            elif pc == "canon2":
                go("done", "canonicalize == path again: read the fd") if canonical else go("refused", "canonicalize != path")
        return out

    def invariant(s):
        a, x, pc, seen, opened = s
        if pc == "done" and opened != "F":
            return "the reader took B's file G as A's"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C1 reading a compartment's file in place while its session swaps links")
    ok &= not report("knowledge promote before the fix (expect a counterexample)", check(*model("promote-before")))
    ok &= not report("open_artifact before the fix (expect a counterexample)", check(*model("open-before")))
    ok &= report("open_artifact with the O_NOFOLLOW walk", check(*model("open-fixed")))
    ok &= report("knowledge promote through the fixed open_artifact", check(*model("promote-fixed")))
    sys.exit(0 if ok else 1)
