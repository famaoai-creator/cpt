"""The software factory's watch of the base tells the person when the base goes from passing to
failing, with nothing about to be merged; once per break, whoever sees it first.

Code: kits/software-factory/processes/watch-base.toml (the states `look`, `watch`, `broken`),
  kits/software-factory/bin/dev-mcp.py `watch_base`, `first_to_tell`, `merge_notes`,
  kits/software-factory/bin/gh-review.py `base_of` (the fact base.checks of a watch)
Property: the person is told at most once of a break (W1); the watch never rests in `broken`
  while the base fails in a break nobody was told of: a later break is told too (W2); nobody is
  told while the base does not fail (W3)
Result: holds in every reachable state (running it prints how many). Each of the three
  known-bad variants gives a counterexample

State: what the base's newest ended checks say (passed, failed, unknown: not ended, not run or
not to be read), which break it is in, how many times the person was told of each break, which
breaks are recorded as told (base.told), whether anyone was told while the base did not fail,
where the watch is, and where one other matter about to be merged is.

Steps:
  github:   the base breaks (a new failing commit), is repaired, or cannot be known for a while.
  person:   lifts a hold.
  source:   base.checks for the watch (watch, broken) and for the matter (wait_base).
  cpt:      the edges of watch-base.toml; watch_base is asked on entering look and when its hold
            is lifted; merge_notes on entering read_merge. Each records the failing commit
            before it tells (one step: the record is locked).

Known-bad variants: no record of what was told (the watch and the matter each tell: W1); broken
without an edge back to watch (a later break never told: W2); the watch taking a base it cannot
know for a failing one (W3).

Limits: two breaks, one other matter. The source looks at every pass before the base breaks
again (it looks every 10 minutes): a base repaired and broken again between two of its looks is
one break to the watch, and that second break is told only by a matter about to be merged (W2
does not cover it). A newer commit that fails while the base still fails is
the same break here, as the watch treats it (told once until the base passes again); develop's
matters may still tell of that newer commit. What the hold's reason says (the commit, the jobs,
the tests) is checked by the tests.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

BREAKS = 2


def model(once=True, back=True, strict=True):
    # (base, break, told per break, recorded per break, false alarm, a pass the source has not
    # looked at yet, the watch, the other matter)
    init = ("passed", 0, (0,) * (BREAKS + 1), (False,) * (BREAKS + 1), False, False, "look", "idle")

    def actions(s):
        base, brk, told, recorded, alarm, unseen, w, other = s
        out = []

        def go(label, **new):
            v = dict(base=base, brk=brk, told=told, recorded=recorded, alarm=alarm, unseen=unseen, w=w, other=other)
            v.update(new)
            out.append((label, tuple(v.values())))

        def tell(label, **new):
            # The record is read and written under one lock: the first tells, the rest do not.
            if once and recorded[brk]:
                return False
            t = told[:brk] + (min(told[brk] + 1, 2),) + told[brk + 1:]
            r = recorded[:brk] + (True,) + recorded[brk + 1:]
            go(label, told=t, recorded=r, alarm=alarm or base != "failed", **new)
            return True

        failing = base == "failed" or (not strict and base == "unknown")
        # GitHub. The source looks at every pass before the base can break again (Limits).
        if base == "passed" and brk < BREAKS and not unseen:
            go("the base breaks", base="failed", brk=brk + 1)
        if base == "passed":
            go("the base's checks cannot be known", base="unknown")
        if base == "unknown":
            go("the base's checks pass", base="passed")
        if base == "failed":
            go("the base is repaired", base="passed", unseen=True)
        # The watch.
        if unseen and base == "passed":
            if w == "broken" and back:
                go("base.checks passed: watch", w="watch", unseen=False)
            else:
                go("base.checks passed", unseen=False)
        if w == "look":
            if not failing:
                go("watch_base: passed or waits", w="watch")
            elif not tell("watch_base: an error, held, told", w="held"):
                go("watch_base: told already", w="broken")
        elif w == "held":
            go("the person lifts the watch's hold", w="look")
        elif w == "watch" and failing:
            go("base.checks failed: look", w="look")
        elif w == "broken" and back and base == "passed" and not unseen:
            go("base.checks passed: watch", w="watch")
        # The other matter: read_merge, wait_base.
        if other == "idle":
            go("pr.checks passed: read_merge", other="read_merge")
        elif other == "read_merge":
            if base != "failed":
                go("merge_notes: merged or again", other="idle")
            elif not tell("merge_notes: an error, held, told", other="held"):
                go("merge_notes: base", other="wait_base")
        elif other == "wait_base" and base == "passed":
            go("base.checks passed: review", other="idle")
        elif other == "held":
            go("the person lifts the matter's hold", other="read_merge")
        return out

    def invariant(s):
        base, brk, told, recorded, alarm, unseen, w, other = s
        if any(n > 1 for n in told):
            return "W1: the person told more than once of one break"
        if w == "broken" and base == "failed" and told[brk] == 0:
            return "W2: the watch rests on a break nobody was told of"
        if alarm:
            return "W3: the person told while the base did not fail"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("The watch tells once when the base breaks, and never while it passes")
    for name, variant in [
        ("no record of what was told", dict(once=False)),
        ("broken never goes back to watch", dict(back=False)),
        ("a base not known taken for a failing one", dict(strict=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("the process and the connector as declared", check(*model()))
    sys.exit(0 if ok else 1)
