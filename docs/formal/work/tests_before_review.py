"""cpt runs a recipe's tests and checks on a delivery before its reviewer is asked, and only the
tree that was tested and reviewed goes on.

Code: src/handoff.rs `checked_review`, `before_review_runs`, `hand_one`, `review_again`
(`FAILED_REVIEWS`); src/intake.rs `Recipe::before_review`; kits/software-factory/bin/dev-mcp.py
`content_tree`, `remember_tested`, `same_as_tested`; kits/software-factory/processes/develop.toml
(verify's `tested`)
Property: the reviewer is asked, and a work accepted after its OK, only about a delivery whose
runs all passed, as cpt recorded them (B1); the runs it is shown are of one tree (B2); a run that
fails never reaches the reviewer, and the rounds bound the loop (B3); what goes on past verify is
the tree the passing tests were of, the one the reviewer was told of (B4)
Result: holds in every reachable state. The code before (the reviewer asked on delivery, no
runs) breaks B1 at once. Not comparing the trees the runs name breaks B2: the tree is written
between the tests and the checks. A verify that does not compare the tree with the one the last
passing full run was of breaks B4: the tree is written while the reviewer reads, and the
written tree goes on

One work of one matter, ROUNDS rounds. The tree is a number that every write raises.
  deliver  the agent's turn writes the tree and cpt delivers it (a round).
  touch    once, at any time after a delivery, something else writes the tree (by hand).
  test     cpt runs the tests on the tree as it is: pass (the connector notes that tree) or fail.
  checks   the same for the checks, after tests that passed.
  decide   a failure sends the work back (no reviewer). Runs of two trees: no reviewer; the
           review counts as failed and is asked again (the runs again) up to FAILED times, then
           the delivery is the person's. Otherwise the reviewer is asked, given the runs.
  review   OK: accepted. CONCERNS: back for another round.
  verify   after the accept: the tree must be the one the last passing test run noted, else
           back to the implementer (a round); then it goes on. Nothing noted (a matter under way
           before the note was kept): verify's own run is the test, and notes the tree. In this
           model every accept follows a passing run, so that branch is only reached by the
           mutation "before".
Not modelled: the other runs that note a tree in the code (the implementer's own full runs,
verify's runs). The implementer's turn ends before cpt's runs on the delivery, which note the
tree last, so a note of the implementer's is never the one verify compares with. verify's own
note is of the tree it brought onto the newest base, which is what goes on, and what a later
verify (a conflict of the pull request) starts from.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ROUNDS = 2
FAILED = 3


def model(variant="fixed"):
    """variant: "fixed"; "before" (no runs: the code before); "no_tree" (the runs' trees not
    compared); "no_tested" (verify does not compare the tree with the noted one)."""
    # state: (rounds used, tree, pc, tests (tree, passed) or None, checks likewise, touched,
    #         what the reviewer was shown or None, the noted tested tree or None,
    #         failed reviews of this delivery, the tree that went on or None)
    init = (0, 0, "due", None, None, False, None, None, 0, None)

    def actions(s):
        h, tree, pc, test, chk, touched, shown, noted, failed, gone = s
        out = []

        def to(pc2, test2=test, chk2=chk, shown2=shown, noted2=noted, failed2=failed, gone2=gone, h2=h, tree2=tree):
            return (h2, tree2, pc2, test2, chk2, touched, shown2, noted2, failed2, gone2)

        if not touched and pc in ("delivered", "tested", "checked", "reviewing", "accepted"):
            out.append(("something else writes the tree", (h, tree + 1, pc, test, chk, True, shown, noted, failed, gone)))
        if pc == "due" and h < ROUNDS:
            out.append(("the agent writes, cpt delivers", to("delivered", None, None, None, noted, 0, None, h + 1, tree + 1)))
        elif pc == "delivered":
            if variant == "before":
                out.append(("the reviewer is asked", to("reviewing", shown2=(test, chk))))
            else:
                out.append(("cpt runs the tests: pass", to("tested", (tree, True), None, None, tree)))
                out.append(("cpt runs the tests: fail", to("tested", (tree, False), None, None)))
        elif pc == "tested":
            if not test[1]:
                out.append(("the tests failed: sent back, no reviewer", to("due", None, None, None)))
            else:
                for ok in (True, False):
                    out.append((f"cpt runs the checks: {'pass' if ok else 'fail'}", to("checked", chk2=(tree, ok))))
        elif pc == "checked":
            if not chk[1]:
                out.append(("the checks failed: sent back, no reviewer", to("due", None, None, None)))
            elif variant != "no_tree" and chk[0] != test[0]:
                if failed + 1 < FAILED:
                    out.append(("runs of two trees: a failed review, asked again", to("delivered", None, None, None, failed2=failed + 1)))
                else:
                    out.append(("runs of two trees, asked enough: the person's", to("person", failed2=failed + 1)))
            else:
                out.append(("the reviewer is asked, given the runs", to("reviewing", shown2=(test, chk))))
        elif pc == "reviewing":
            out.append(("OK: accepted", to("accepted")))
            out.append(("CONCERNS: back for a round", to("due", None, None, None)))
        elif pc == "accepted":
            if variant != "no_tested" and noted is not None and tree != noted:
                out.append(("verify: the tree is not the tested one: back", to("due", None, None, None)))
            else:
                out.append(("verify: it goes on", to("gone", noted2=tree, gone2=tree)))
        return out

    def invariant(s):
        h, tree, pc, test, chk, touched, shown, noted, failed, gone = s
        if pc in ("reviewing", "accepted", "gone"):
            t, c = shown
            if t is None or c is None or not t[1] or not c[1]:
                return "B1: the reviewer was asked about a delivery whose runs had not all passed"
            if t[0] != c[0]:
                return "B2: the reviewer was shown runs of two trees as one"
        if h > ROUNDS or failed > FAILED:
            return "B3: more rounds, or more reviews of a delivery, than allowed"
        if pc == "gone" and gone != shown[0][0]:
            return "B4: a tree other than the one tested and reviewed went on"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("tests and checks before the review; only the tested tree goes on")
    ok &= not report("before: the reviewer asked on delivery (expect B1)", check(*model("before")))
    ok &= not report("the trees the runs name not compared (expect B2)", check(*model("no_tree")))
    ok &= not report("verify does not compare with the tested tree (expect B4)", check(*model("no_tested")))
    ok &= report("as fixed: B1, B2, B3, B4", check(*model("fixed")))
    sys.exit(0 if ok else 1)
