"""Replacing a file whole.

Code: cpt_client::files::replace, replace_private and create_new (crates/cpt-client/src/lib.rs); used by src/backup.rs, src/document.rs, src/runtime.rs, projects/console/src/project_panel.rs, projects/console/src/review.rs and projects/browser/src/bridge.rs and projects/browser/src/run.rs
Property: when two writers replace the same path at once, every reader sees the old whole file or one new whole file, never a half-written or mixed one; when two writers create the same new path, at most one succeeds
Result: replacement holds in all 205 reachable states, and creation in all 17. Writing directly at the final name lets a reader see a half-written file (2 steps); checking existence separately from publishing lets both creators succeed (8 steps)

Each writer writes its whole text to its own temporary file first; publishing it is one
rename. The rename itself is the filesystem's atomic operation and is one step of the
model. The known-bad variant writes directly at the final name, where a reader can look
between the first and second half.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TEXT = ("A", "B")
OLD = "old"


def model(direct=False):
    # state: (final, procs, reads)
    #   final: None | (text, whole); procs: start | half | whole | done per writer
    #   reads: the contents readers observed at the final path
    init = ((OLD, True), ("start", "start"), ())

    def actions(s):
        final, procs, reads = s
        out = []
        for i, p in enumerate(procs):
            text = TEXT[i]

            def at(q, i=i):
                return procs[:i] + (q,) + procs[i + 1:]

            if p == "start":
                if direct:
                    # Open the final name and write the first half there.
                    out.append((f"w{i} writes its first half at the final name", ((text, False), at("half"), reads)))
                else:
                    out.append((f"w{i} writes its first half to its temporary file", (final, at("half"), reads)))
            elif p == "half":
                if direct:
                    out.append((f"w{i} finishes the final file", ((text, True), at("done"), reads)))
                else:
                    out.append((f"w{i} finishes its temporary file", (final, at("whole"), reads)))
            elif p == "whole":
                # rename(2): the new file appears at the final name in one step.
                out.append((f"w{i} renames its file into place", ((text, True), at("done"), reads)))
        if final is not None and len(reads) < 4:
            out.append(("read", (final, procs, reads + (final,))))
        return out

    def invariant(s):
        final, procs, reads = s
        for seen in reads:
            if not seen[1]:
                return "a reader saw a half-written file"
            if seen[0] not in (OLD,) + TEXT:
                return "a reader saw mixed contents"
        return None

    return init, actions, invariant


def create_model(racy=False):
    # state: (final, procs, successes)
    #   final: None before creation, then the creator's whole text
    #   procs: start | half | whole | checked-free | done | failed per writer
    init = (None, ("start", "start"), 0)

    def actions(s):
        final, procs, successes = s
        out = []
        for i, p in enumerate(procs):
            text = TEXT[i]

            def at(q, i=i):
                return procs[:i] + (q,) + procs[i + 1:]

            if p == "start":
                out.append((f"w{i} writes the first half of its temporary file", (final, at("half"), successes)))
            elif p == "half":
                out.append((f"w{i} finishes its temporary file", (final, at("whole"), successes)))
            elif p == "whole":
                if racy:
                    # The known-bad shape: look at the target now, publish later.
                    if final is None:
                        out.append((f"w{i} sees no target", (final, at("checked-free"), successes)))
                    else:
                        out.append((f"w{i} sees the target and stops", (final, at("failed"), successes)))
                elif final is None:
                    # renameat2(RENAME_NOREPLACE), or the OS's equivalent: the check and
                    # the publish are this one step.
                    out.append((f"w{i} creates the target", (text, at("done"), successes + 1)))
                else:
                    out.append((f"w{i} finds the target exists", (final, at("failed"), successes)))
            elif p == "checked-free":
                # Another creator may have arrived since the separate check.
                out.append((f"w{i} publishes after its earlier check", (text, at("done"), successes + 1)))
        return out

    def invariant(s):
        final, procs, successes = s
        if successes > 1:
            return "two writers both created one new file"
        if final is not None and successes == 0:
            return "a file appeared without a successful create"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("cpt_client::files::replace: readers see only whole files")
    good = True
    good &= not report("write directly at the final name (expect a counterexample)", check(*model(direct=True)))
    good &= report("write a temporary file, then rename", check(*model()))
    print("cpt_client::files::create_new: at most one writer creates a new file")
    good &= not report("check existence, then publish (expect a counterexample)", check(*create_model(racy=True)))
    good &= report("publish only if free, in one filesystem step", check(*create_model()))
    sys.exit(0 if good else 1)
