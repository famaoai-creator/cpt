"""The software factory tells the person once when the base breaks, by its own merge or by
someone else's push, and the other matters about to be merged wait for the base instead of
each being held.

Code: kits/software-factory/processes/develop.toml (the states `tidy_merged`, `follow_base`,
  `base_broken`, `read_merge`, `merge` and `wait_base`), kits/software-factory/bin/dev-mcp.py
  `base_checks`, `merge_notes`, `first_to_tell`, kits/software-factory/bin/gh-review.py
  `commit_word`, `base_of`
Property: the person is told at most once of a failing commit (F1); at most one matter is held
  for it (F2); a merge whose commit fails is told (F3); a matter waiting for the base can go on
  as soon as it passes, with no person (F4); no matter waits for a failing base the person was
  not told of (F5)
Result: holds in every reachable state (running it prints how many). Each of the five
  known-bad variants gives a counterexample

State: where the merged matter is (following, held, done), what the checks of its merge's
commit say, whether someone else's push broke the base after that, whether the failing commit
is recorded as told, how many times the person was told, whether the base was repaired since,
and where each of two other matters is.

Steps:
  github:   the checks of the merge's commit end, passed or failed; once they passed, a push
            by someone else may break the base.
  person:   repairs the base (a newer commit that passes) once it fails; lifts a hold.
  source:   merge.checks for the merged matter; base.checks and pr.checks for the others.
  cpt:      the edges of develop.toml; base_checks is asked on entering base_broken and when
            its hold is lifted; merge_notes on entering read_merge. Each records the failing
            commit before it tells (one step: the record is locked).

Known-bad variants: the merged matter not followed (done at once: F3), the following ended
while a check still runs (F3), no record of what was told (each tells: F1, F2), merge_notes
never telling (the first version of this change: F5), wait_base without an edge on the base
passing (F4).

Limits: one failing commit of the base: either the merge's, or a push's after the merge
passed. A second commit that fails is told again, as it is another failure; the model does not
claim otherwise. Two other matters; one merge of the factory followed. What the hold's reason
says (the commit, the checks) is checked by the tests.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

OTHERS = 2


def model(follow=True, ends=True, once=True, tells=True, goes_on=True):
    # (the merged matter, its merge's checks, pushed, recorded, told, repaired, the others)
    init = ("follow", "pending", False, False, 0, False, ("review",) * OTHERS)

    def actions(s):
        a, ci, pushed, recorded, told, repaired, others = s
        fails = (ci == "failed" or pushed) and not repaired
        out = []

        def go(label, **new):
            v = dict(a=a, ci=ci, pushed=pushed, recorded=recorded, told=told, repaired=repaired, others=others)
            v.update(new)
            out.append((label, tuple(v.values())))

        def tell(label, **new):
            # The record is read and written under one lock: the first tells, the rest do not.
            if once and recorded:
                return False
            go(label, recorded=True, told=min(told + 1, 2), **new)
            return True

        # GitHub, and the person.
        if ci == "pending":
            go("the merge's checks pass", ci="passed")
            go("a check of the merge fails", ci="failed")
        if ci == "passed" and not pushed and not repaired:
            go("someone else's push breaks the base", pushed=True)
        if fails:
            go("the person repairs the base", repaired=True)
        # The merged matter: follow_base, base_broken.
        if a == "follow":
            if not follow:
                go("tidy: done, nothing followed", a="done")
            elif ci == "passed":
                go("merge.checks passed: done", a="done")
            elif ci == "failed":
                if not tell("merge.checks failed: base_broken, held, told", a="held"):
                    go("merge.checks failed: base_broken, told already: done", a="done")
            elif not ends:
                go("the following ends while a check runs", a="done")
        elif a == "held":
            if repaired or not tell("the hold lifted: base_checks holds again", a="held"):
                go("the hold lifted: base_checks: done", a="done")
        # The other matters: read_merge, merge, wait_base.
        for i, b in enumerate(others):
            def to(label, where, i=i, how=go):
                return how(f"{label} ({i})", others=others[:i] + (where,) + others[i + 1:])

            if b == "review":
                to("pr.checks passed", "read_merge")
            elif b == "read_merge":
                if not fails:
                    to("merge_notes: success", "merge")
                elif not (tells and to("merge_notes: an error, held, told", "held", how=tell)):
                    to("merge_notes: base", "wait_base")
            elif b == "merge":
                to("merge: again, the base fails" if fails else "merged", "review" if fails else "merged")
            elif b == "wait_base" and goes_on and not fails:
                to("base.checks passed", "review")
            elif b == "held":
                to("the person lifts the hold", "read_merge")
        return out

    def invariant(s):
        a, ci, pushed, recorded, told, repaired, others = s
        fails = (ci == "failed" or pushed) and not repaired
        if told > 1:
            return "F1: the person told more than once of one failing commit"
        if others.count("held") + (a == "held") > 1:
            return "F2: more than one matter held for one failing base"
        if a == "done" and ci == "failed" and told == 0:
            return "F3: a base the factory's merge broke, never told"
        if "wait_base" in others and not fails and not any(l.startswith("base.checks passed") for l, _ in actions(s)):
            return "F4: the base passes, and a waiting matter cannot go on"
        if "wait_base" in others and fails and told == 0:
            return "F5: matters wait for a failing base nobody was told of"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("The factory tells once of a failing base, whoever broke it; the others wait for it")
    for name, variant in [
        ("the merged matter not followed", dict(follow=False)),
        ("the following ended while a check runs", dict(ends=False)),
        ("no record of what was told", dict(once=False)),
        ("merge_notes never tells", dict(tells=False)),
        ("wait_base never goes on", dict(goes_on=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("the process and the connector as declared", check(*model()))
    sys.exit(0 if ok else 1)
