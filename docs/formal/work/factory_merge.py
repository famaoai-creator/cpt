"""The software factory merges by a rule: only what was checked and read, never under a hold.

Code: kits/software-factory/processes/develop.toml (the states `review`, `read_merge`, `merge`,
  `wait_merge` and `wait_base`), kits/software-factory/bin/dev-mcp.py `merge_notes`, `merge`, src/act.rs
  `deliver`
Property: what the rule merges is a commit whose checks passed (F1) and that the second reader
  read (F3); no merge is begun while a hold is on (F2), and none is sent when the base's checks
  were failing at the last look (F4)
Result: holds in every reachable state (running it prints how many). Each of the five known-bad
  variants gives a counterexample

State: where the matter is, the pull request's commit (0, 1, 2) and what its checks say, the
commit the waiting merge is bound to and the one the second reader read, whether a hold is on,
whether the base's own checks fail, how far one merge call has come, and what was merged.

Steps:
  github:     a check ends, somebody pushes a commit, the base's checks fail or pass again;
              at any time, between any two steps of cpt's as well.
  cpt:        the edges of develop.toml; the merge is asked for with the commit merge_notes saw.
  key:        the second reader reads the text of one commit and says yes.
  person:     puts a hold on and lifts it (bounded), merges by hand.
  merge:      three steps: cpt looks for a hold and begins; the connector looks at everything
              again; GitHub merges if the pull request is at the commit it was told.

Known-bad variants: the connector does not look again and GitHub is not told the commit (F1),
GitHub alone is not told it (F1: a push between the look and the merge), no look at the hold
when the call begins (F2), the call bound to the newest commit instead of the one read (F3), the
base not looked at (F4).

Limits: three commits and at most two holds. The connector's second look is one step. Of what
can change between that look and GitHub's merge, a new commit is in the model (GitHub refuses
it); changes asked for, a hold or a base that breaks in that time cannot stop the merge, and the
properties do not claim it. That GitHub merges no commit but the one it was told is taken as
true. The list of paths and the size of the difference are outside the model: the tests check
them.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

COMMITS, HOLDS = 3, 2


def model(look=True, told=True, hold=True, bound=True, base=True):
    # (at, commit, its checks, bound to, read, held, holds left, base fails, call, wrong)
    init = ("review", 0, "pending", None, None, False, HOLDS, False, None, None)

    def actions(s):
        at, commit, ci, sha, read, held, holds, broken, call, wrong = s
        out = []

        def go(label, **new):
            v = dict(at=at, commit=commit, ci=ci, sha=sha, read=read, held=held, holds=holds, broken=broken, call=call, wrong=wrong)
            v.update(new)
            out.append((label, tuple(v.values())))

        if at == "done" or wrong:
            return out
        # GitHub, and whoever pushes.
        if ci == "pending":
            go("the checks pass", ci="passed")
            go("a check fails", ci="failed")
        if commit + 1 < COMMITS:
            go("a commit is pushed", commit=commit + 1, ci="pending")
        go("the base's checks " + ("pass again" if broken else "fail"), broken=not broken)
        # The person.
        if held:
            go("the hold is lifted", held=False)
        elif holds:
            go("a hold is put on", held=True, holds=holds - 1)
        go("the person merges", at="done")
        if at == "review" and ci == "passed" and not held:
            go("source: passed", at="read_merge")
        elif at == "read_merge" and not held:
            if ci != "passed":
                go("merge_notes: again", at="review")
            elif broken and base:
                go("merge_notes: base, it waits", at="wait_base")
                go("merge_notes: the first to see it, an error, cpt holds", held=True)
            else:
                go("merge_notes: success", at="merge", sha=commit, read=None)
        elif at == "wait_base" and not broken and not held:
            go("source: the base passed", at="review")
        elif at == "merge":
            if call is None:
                if read is None:
                    go("the second reader says yes", read=sha)
                elif not held or not hold:
                    if held:
                        go("the call begins under a hold", wrong="F2: a merge begun under a hold")
                    else:
                        go("the call begins", call="begun", sha=sha if bound else commit)
                if ci == "failed":
                    go("source: failed", at="review", sha=None, read=None)
            elif call == "begun":
                if look and broken and base:
                    # From version 10 of the process: `base`, it waits for the base.
                    go("the connector refuses: base, it waits", at="wait_base", call=None, sha=None, read=None)
                elif look and (commit != sha or ci != "passed"):
                    go("the connector refuses: again", at="review", call=None, sha=None, read=None)
                elif broken and look:
                    go("sent though the base fails", wrong="F4: a merge sent while the base fails")
                else:
                    go("the connector sends it", call="sent")
            elif told and commit != sha:
                go("GitHub refuses: another commit", at="review", call=None, sha=None, read=None)
            elif ci != "passed":
                go("GitHub merges", wrong="F1: merged a commit whose checks did not pass")
            elif commit != read:
                go("GitHub merges", wrong="F3: merged a commit the second reader did not read")
            else:
                go("GitHub merges", at="done", call=None)
        return out

    def invariant(s):
        return s[-1]

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("The factory merges by a rule: only what was checked and read, never under a hold")
    for name, variant in [
        ("nothing looked at again, GitHub not told the commit", dict(look=False, told=False)),
        ("GitHub not told the commit", dict(told=False)),
        ("the hold not looked at when the call begins", dict(hold=False)),
        ("the call bound to the newest commit, not the one read", dict(bound=False)),
        ("the base not looked at", dict(base=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("the process and the connector as declared", check(*model()))
    sys.exit(0 if ok else 1)
