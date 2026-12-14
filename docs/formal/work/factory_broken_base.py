"""The software factory tells the person once when its own merge breaks the base; a matter about
to be merged that finds the base failing (at read_merge or at the moment of merging) waits for it
and is never held for it; and a hold put for a failing base, by an earlier version of the process
or by base_broken, does not outlive the failure: cpt lifts it once the base passes.

Code: kits/software-factory/processes/develop.toml (version 11: the states `tidy_merged`,
  `follow_base`, `base_broken`, `read_merge`, `merge` and `wait_base`, and the `lift` of
  `read_merge` and `base_broken`), kits/software-factory/bin/dev-mcp.py `base_checks`,
  `merge_notes`, `merge`, `first_to_tell`, kits/software-factory/bin/gh-review.py `commit_word`,
  `base_of`, src/matter.rs `lift_ended`, src/autonomy/holds.rs `unhold_ended`
Property: the person is told at most once of a failing commit of the factory's merge (F1); a merge
  whose commit fails is told (F3); a matter waiting for the base can go on as soon as it passes,
  with no person (F4); no matter about to be merged is held because the base fails (F5); no
  matter stays held only because of a base failure that has ended: cpt can lift it, with no
  person (F6); cpt never lifts such a hold while the base still fails (F7); cpt never lifts a hold
  put for anything else (F8)
Result: holds in every reachable state (running it prints how many). Each of the eight
  known-bad variants gives a counterexample; versions 9 and 10 of the process (merge_notes holds the
  first matter to see the base fail, nothing lifts it) is two of them (F5, F6)

State: where the merged matter is (following, held, done), what the checks of its merge's commit
say, whether someone else's push broke the base after that, whether a failure from before (the
one an earlier version held a matter for) is still on, whether the failing commit is recorded as
told, how many times the person was told, whether the base was repaired since, and where each of
three other matters is: one held by an earlier version because the base failed, one held for
another reason (the base cannot be known), one in review.

Steps:
  github:   the checks of the merge's commit end, passed or failed; once they passed, a push
            by someone else may break the base.
  person:   repairs the base (a newer commit that passes) while it fails; lifts any hold.
  source:   merge.checks for the merged matter; base.checks and pr.checks for the others, held
            ones too where their state declares `lift`.
  cpt:      the edges of develop.toml; base_checks is asked on entering base_broken and when its
            hold is lifted; merge_notes on entering read_merge, merge on entering merge. A hold
            the state's `lift` names is lifted once base.checks says passed.

Known-bad variants: the merged matter not followed (done at once: F3), the following ended while
a check still runs (F3), no record of what was told (each tells: F1), merge_notes holding the
first to see the base fail (version 7 to 10: F5), wait_base without an edge on the base passing
(F4), no `lift` (version 9 and 10: F6), a lift that does not wait for the base to pass (F7), a lift of
any hold of the state (F8).

Limits: one failing commit of the base: either the merge's, or a push's after the merge passed,
besides the earlier failure. A base broken by someone else is no longer told by holding a matter
about to be merged (version 11): GitHub tells it, and `cpt matter list` shows the matters in
wait_base. What the hold's reason says, and that `said` matches the connector's words, is checked
by the tests.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(follow=True, ends=True, once=True, tells=False, goes_on=True, lift=True, waits=True, only=True):
    # (the merged matter, its merge's checks, pushed, the earlier failure on, recorded, told,
    #  repaired, the others)
    init = ("follow", "pending", False, True, False, 0, False, ("held_base", "held_other", "review"))

    def failing(ci, pushed, old, repaired):
        return old or ((ci == "failed" or pushed) and not repaired)

    def actions(s):
        a, ci, pushed, old, recorded, told, repaired, others = s
        fails = failing(ci, pushed, old, repaired)
        passes = not fails
        out = []

        def go(label, **new):
            v = dict(a=a, ci=ci, pushed=pushed, old=old, recorded=recorded, told=told, repaired=repaired, others=others)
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
            go("the person repairs the base", repaired=True, old=False)
        # cpt lifts a hold of the state's `lift` once base.checks says passed.
        may_lift = lift and (passes or not waits)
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
            if repaired or not tell("the person lifts the hold: base_checks holds again", a="held"):
                go("the person lifts the hold: base_checks: done", a="done")
            if may_lift:
                # Asked again: told already, or the base passes again.
                go("cpt lifts base_broken's hold: base_checks: done", a="done")
        # The other matters: read_merge, merge, wait_base, and the holds.
        for i, b in enumerate(others):
            def to(label, where, i=i, how=go):
                return how(f"{label} ({i})", others=others[:i] + (where,) + others[i + 1:])

            if b == "review":
                to("pr.checks passed", "read_merge")
            elif b == "read_merge":
                if passes:
                    to("merge_notes: success", "merge")
                elif not (tells and to("merge_notes: an error, held, told", "held_new", how=tell)):
                    to("merge_notes: base", "wait_base")
            elif b == "merge":
                if passes:
                    to("merged", "merged")
                else:
                    to("merge: base, nothing merged", "wait_base")
            elif b == "wait_base" and goes_on and passes:
                to("base.checks passed", "review")
            elif b in ("held_base", "held_new", "held_other"):
                to("the person lifts the hold", "read_merge")
                if may_lift and (b != "held_other" or not only):
                    to("cpt lifts the hold", "read_merge")
        return out

    def invariant(s):
        a, ci, pushed, old, recorded, told, repaired, others = s
        fails = failing(ci, pushed, old, repaired)
        acts = [l for l, _ in actions(s)]
        lifts = [l for l in acts if l.startswith("cpt lifts")]
        if told > 1:
            return "F1: the person told more than once of one failing commit"
        if a == "done" and ci == "failed" and told == 0:
            return "F3: a base the factory's merge broke, never told"
        if "wait_base" in others and not fails and not any(l.startswith("base.checks passed") for l in acts):
            return "F4: the base passes, and a waiting matter cannot go on"
        if "held_new" in others:
            return "F5: a matter about to be merged held because the base fails"
        held = [i for i, b in enumerate(others) if b in ("held_base", "held_new")]
        if not fails and (any(f"cpt lifts the hold ({i})" not in lifts for i in held) or (a == "held" and not any("base_broken" in l for l in lifts))):
            return "F6: the base passes, and a matter held for its failure stays held for the person"
        if fails and lifts:
            return "F7: cpt lifts a hold for the base while the base still fails"
        if any(f"cpt lifts the hold ({i})" in lifts for i, b in enumerate(others) if b == "held_other"):
            return "F8: cpt lifts a hold put for something else"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A failing base: matters about to be merged wait for it; holds for it end with it")
    for name, variant in [
        ("the merged matter not followed", dict(follow=False)),
        ("the following ended while a check runs", dict(ends=False)),
        ("no record of what was told", dict(once=False)),
        ("merge_notes holds the first to see the base fail (version 9)", dict(tells=True)),
        ("wait_base never goes on", dict(goes_on=False)),
        ("no lift (version 9)", dict(lift=False)),
        ("a lift that does not wait for the base to pass", dict(waits=False)),
        ("a lift of any hold of the state", dict(only=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("the process and the connector as declared", check(*model()))
    sys.exit(0 if ok else 1)
