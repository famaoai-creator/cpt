"""C2: what `cpt work accept` copies to out/ is what was reviewed (src/work.rs `verdict`,
src/life.rs `promote` and `place`).

The person accepts a delivered work. Under the acceptance lock, `verdict` checks each
artifact against its evidence (`artifact_gaps`: fingerprint of work/<file> == evidence
sha256), then `life::promote` reads work/<file> again and writes those bytes to out/.
The session's work/ is its own: it may rewrite the file at any moment (the acceptance lock
is cpt's, not the session's). out/ is then what `cpt share` passes on and channels draft
from.

Steps: one fingerprint (gap check), one read (copy), one write to out/. The session's
rewrite is one step (its content: the reviewed R, or another U).

Invariant: out/ never holds bytes other than the reviewed R.
`fixed=True`: `place` gets the evidence sha256 and copies only bytes that match it.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(fixed):
    # state: (work_file, pc, read_bytes, out)
    init = ("R", "gaps", None, None)

    def actions(s):
        work, pc, got, out = s
        acts = []
        for new in ("R", "U"):
            if new != work:
                acts.append(("session: rewrites work/report.md with %s" % new, (new, pc, got, out)))
        if pc == "gaps":
            if work == "R":
                acts.append(("accept: artifact_gaps: fingerprint == evidence (R)", (work, "read", got, out)))
            else:
                acts.append(("accept: artifact_gaps: changed since its evidence: refused", (work, "refused", got, out)))
        elif pc == "read":
            acts.append(("accept: place reads work/report.md (%s)" % work, (work, "write", work, out)))
        elif pc == "write":
            if fixed and got != "R":
                acts.append(("accept: place: sha256 != evidence: nothing copied", (work, "refused", got, out)))
            else:
                acts.append(("accept: place writes out/report.md (%s)" % got, (work, "done", got, got)))
        return acts

    def invariant(s):
        return "out/ holds bytes nobody reviewed" if s[3] not in (None, "R") else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C2 accept copies the reviewed bytes")
    ok &= not report("before the fix (expect a counterexample)", check(*model(fixed=False)))
    ok &= report("with the evidence sha256 checked on the bytes copied", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
