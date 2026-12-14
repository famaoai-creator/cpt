"""E8: an edge that waits for a decision by a named one, confirmed, is passed only by such a
decision (crates/cpt-work/src/matter.rs: the `Kind::Decision` arm of `cause_for`; src/matter.rs:
its ledger reading in `cause_for`; crates/cpt-work/src/ledger.rs: fold; src/ledger.rs: issues,
standing; crates/cpt-work/src/process.rs: Cause::takes_decision).

One issue of the ledger, and one matter waiting in a state whose edge is
    cause = { decision = "<case>/<issue>", by = "<X>", confirmed = true }
or the same with evidence_from = "<a pull source>" (src/intake.rs: pulled_as). The evidence of
a decision is none (stated), a file someone put there (hand), or bytes cpt read itself
through that source (pull); a confirmation may add either to the standing decision.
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
  D2 with evidence_from, also only when that decision's own evidence was read by cpt
Variants (each must give a counterexample):
  old           the code before by/confirmed: standing is enough
  line_who      who decided is read from the line as first written (corrections not folded)
  issue_sure    the evidence is read from the issue (the best of any of its decisions)
  hand          the code before evidence_from: confirmed is enough
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX_DECISIONS = 3
MAX_CORRECTIONS = 1


RANK = {"": 0, "hand": 1, "pull": 2}


def model(variant="", ask_from=True):
    # decision: (who as first written, who as corrected, evidence)   evidence: "" | "hand" | "pull"
    # state: (decisions, flag, corrections, matter, bad)   flag: "" | "withdrawn" | "reopened"
    init = ((), "", 0, "wait", "")

    def stands(ds, flag, i):
        return flag == "" and i == len(ds) - 1

    def takes(ds, i):
        written, who, ev = ds[i]
        if variant == "old":
            return True
        if variant == "line_who":
            who = written
        if variant == "issue_sure":
            ev = max((d[2] for d in ds), key=RANK.get)
        return who == "X" and good(ev, variant)

    def good(ev, variant=""):
        return ev == "pull" if ask_from and variant != "hand" else ev != ""

    def name(ev):
        return {"": "stated", "hand": "confirmed by a file put there", "pull": "confirmed by what cpt read"}[ev]

    def actions(s):
        ds, flag, corr, matter, bad = s
        if bad:
            return []
        out = []
        if len(ds) < MAX_DECISIONS and flag != "withdrawn":
            for who in ("X", "O"):
                for ev in ("", "hand", "pull"):
                    label = f"person records a decision by {who}, {name(ev)}"
                    out.append((label, (ds + ((who, who, ev),), "", corr, matter, bad)))
        if ds and flag == "":
            written, who, ev = ds[-1]
            for more in ("hand", "pull"):
                if RANK[more] > RANK[ev]:
                    out.append((f"person confirms the standing decision: {name(more)}", (ds[:-1] + ((written, who, more),), flag, corr, matter, bad)))
            if corr < MAX_CORRECTIONS:
                other = "O" if who == "X" else "X"
                out.append((f"person corrects who decided it: {other}", (ds[:-1] + ((written, other, ev),), flag, corr + 1, matter, bad)))
            out.append(("person withdraws the issue", (ds, "withdrawn", corr, matter, bad)))
            out.append(("person reopens the issue", (ds, "reopened", corr, matter, bad)))
        if matter == "wait":
            for i in range(len(ds)):
                if stands(ds, flag, i) and takes(ds, i):
                    _, who, ev = ds[i]
                    why = "" if who == "X" and good(ev) else f"moved by E{i + 1}: by {who}, {name(ev)}"
                    out.append((f"tick: the matter moves by E{i + 1}", (ds, flag, corr, "go", why)))
                    break
        return out

    return init, actions, lambda s: s[4] or None


def main():
    ok = True
    print("E8 a decision edge with by and confirmed (D1), and evidence_from (D2)")
    ok &= report("current code, by and confirmed", check(*model(ask_from=False)))
    ok &= report("current code, with evidence_from", check(*model()))
    for variant, what in (
        ("old", "before by/confirmed"),
        ("line_who", "who from the line as written"),
        ("issue_sure", "evidence from the issue"),
        ("hand", "before evidence_from"),
    ):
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
