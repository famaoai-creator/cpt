"""E8: an edge that waits for a decision by a named one, confirmed, is passed only by such a
decision (src/matter.rs: the `Kind::Decision` arm of the cause search; src/ledger.rs: fold,
standing; src/process.rs: Cause::takes_decision).

One issue of the ledger, and one matter waiting in a state whose edge is
    cause = { decision = "<case>/<issue>", by = "<X>", confirmed = true }
The person (at a terminal; the ledger's lock makes each a single step) may:
  decide     a new decision by X or by another (O), stated or confirmed; it supersedes the
             one that stands
  confirm    the standing decision (the `confirmed` line names it)
  correct    who decided the standing decision (the record was wrong from the start)
  withdraw / reopen   the issue
A tick, under the matter lock, folds the ledger once and looks at each decided line not yet
used: the decision must stand (it is the issue's current one; the issue is neither
withdrawn nor reopened), and the edge must take it.
  D1 the matter moves only by a decision that, when the tick read the ledger, stood, was
     X's (as corrected) and was confirmed (itself, not an earlier decision of the issue)
Variants (each must give a counterexample):
  old           the code before by/confirmed: standing is enough
  line_who      who decided is read from the line as first written (corrections not folded)
  issue_sure    confirmed is read from the issue (any of its decisions was confirmed)
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX_DECISIONS = 3
MAX_CORRECTIONS = 1


def model(variant=""):
    # decision: (who as first written, who as corrected, confirmed)
    # state: (decisions, flag, corrections, matter, bad)   flag: "" | "withdrawn" | "reopened"
    init = ((), "", 0, "wait", "")

    def stands(ds, flag, i):
        return flag == "" and i == len(ds) - 1

    def takes(ds, i):
        written, who, sure = ds[i]
        if variant == "old":
            return True
        if variant == "line_who":
            who = written
        if variant == "issue_sure":
            sure = any(d[2] for d in ds)
        return who == "X" and sure

    def actions(s):
        ds, flag, corr, matter, bad = s
        if bad:
            return []
        out = []
        if len(ds) < MAX_DECISIONS and flag != "withdrawn":
            for who in ("X", "O"):
                for sure in (False, True):
                    label = f"person records a decision by {who}, {'confirmed' if sure else 'stated'}"
                    out.append((label, (ds + ((who, who, sure),), "", corr, matter, bad)))
        if ds and flag == "":
            written, who, sure = ds[-1]
            if not sure:
                out.append(("person confirms the standing decision", (ds[:-1] + ((written, who, True),), flag, corr, matter, bad)))
            if corr < MAX_CORRECTIONS:
                other = "O" if who == "X" else "X"
                out.append((f"person corrects who decided it: {other}", (ds[:-1] + ((written, other, sure),), flag, corr + 1, matter, bad)))
            out.append(("person withdraws the issue", (ds, "withdrawn", corr, matter, bad)))
            out.append(("person reopens the issue", (ds, "reopened", corr, matter, bad)))
        if matter == "wait":
            for i in range(len(ds)):
                if stands(ds, flag, i) and takes(ds, i):
                    _, who, sure = ds[i]
                    why = "" if who == "X" and sure else f"moved by E{i + 1}: by {who}, {'confirmed' if sure else 'stated only'}"
                    out.append((f"tick: the matter moves by E{i + 1}", (ds, flag, corr, "go", why)))
                    break
        return out

    return init, actions, lambda s: s[4] or None


def main():
    ok = True
    print("E8 a decision edge with by and confirmed (D1)")
    ok &= report("current code", check(*model()))
    for variant, what in (("old", "before by/confirmed"), ("line_who", "who from the line as written"), ("issue_sure", "confirmed from the issue")):
        seen, bad = check(*model(variant))
        found = bad is not None
        print(f"  {'OK  ' if found else 'FAIL'} {what}: {'counterexample in ' + str(len(bad[1])) + ' steps: ' + bad[0] if found else 'no counterexample (the model checks nothing)'}")
        if found:
            for i, step in enumerate(bad[1], 1):
                print(f"         {i:2}. {step}")
        ok &= found
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
