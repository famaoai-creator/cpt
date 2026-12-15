"""The software factory asks for the base's checks that did not run (cancelled, no runner) to run
again, a bounded number of times, and tells the person once when they still did not run; the
matters about to be merged wait meanwhile, none is held for a broken base and none is merged.

Code: kits/software-factory/processes/develop.toml (the states `read_merge`, `rerun_base`,
  `wait_base`, `wait_base_told`), kits/software-factory/bin/dev-mcp.py `rerun_not_run`,
  `base_passes`, `merge_notes`, `first_to_tell`, kits/software-factory/bin/gh-review.py
  `state_of`, `commit_word`, `base_of`
Property: the factory asks for a re-run at most DEV_MCP_NOT_RUN_RERUNS times per commit, whoever
  else asked (R1); the person is told at most once and at most one matter is held (R2); nothing
  is merged while the base's newest ended checks did not run (R3); the person is told only once
  the re-runs are used up, never as for a failure at once (R4); a waiting matter can go on as
  soon as the base passes, with no person (R5)
Result: holds in every reachable state (running it prints how many). Each of the five
  known-bad variants gives a counterexample

State: what the base's newest commit's checks are (not_run, running again, passed), GitHub's
count of the re-runs (the factory's and the person's), the factory's own asks, whether that
commit is recorded as told, how many times the person was told, whether a merge was made while
the checks did not run, whether the person was told before the re-runs were used up, and where
each of two matters is.

Steps:
  github:   checks running again end: not run again, or passed.
  person:   runs them again on GitHub (counted by GitHub like the factory's); lifts a hold.
  source:   base.checks for the matters that wait (while the checks run again, the base as
            merge_notes looks at it is its older commit that passed: "as for a base still
            running").
  cpt:      the edges of develop.toml; merge_notes on entering read_merge, rerun_not_run on
            entering rerun_base and when its hold is lifted. The told record is read and written
            under one lock (one step).

Known-bad variants: the connector does not read GitHub's count (asks for ever: R1), no record
of what was told (each tells: R2), not run taken as passed by merge_notes (R3), not run taken as
a failure and told at once (the code before this change: R4), wait_base_told without an edge on
the base passing (R5).

Limits: one commit of the base, two matters, MOST = 2. A newer commit of the base is another
commit with its own count and record; the model does not follow it. What the hold's reason says
(GitHub's words) is checked by the tests.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MATTERS = 2
MOST = 2


def model(counts=True, once=True, apart=True, asks_first=True, goes_on=True):
    # (checks, GitHub's count, the factory's asks, recorded, told, merged while not run,
    #  told early, the matters)
    init = ("not_run", 0, 0, False, 0, False, False, ("review",) * MATTERS)

    def actions(s):
        ci, attempts, asked, recorded, told, bad_merge, early, matters = s
        out = []

        def go(label, **new):
            v = dict(ci=ci, attempts=attempts, asked=asked, recorded=recorded, told=told, bad_merge=bad_merge, early=early, matters=matters)
            v.update(new)
            out.append((label, tuple(v.values())))

        # GitHub, and the person.
        if ci == "running":
            go("the checks do not run again", ci="not_run")
            go("the checks pass", ci="passed")
        if ci == "not_run" and attempts <= MOST:
            go("the person runs them again on GitHub", ci="running", attempts=attempts + 1)

        for i, m in enumerate(matters):
            def to(label, where, i=i, **new):
                go(f"{label} ({i})", matters=matters[:i] + (where,) + matters[i + 1:], **new)

            def tell(label, where):
                # first_to_tell: the record is read and written under one lock.
                if once and recorded:
                    to(f"{label}: told already", where)
                else:
                    to(f"{label}: an error, held, told", "held", recorded=True, told=min(told + 1, 2), early=early or attempts < MOST)

            if m == "review":
                to("pr.checks passed", "read_merge")
            elif m == "read_merge":
                if ci == "not_run" and not apart:
                    to("merge_notes: the base passes (not run taken as passed)", "merged", bad_merge=True)
                elif ci == "not_run" and not asks_first:
                    tell("merge_notes: the base fails (not run taken as failed)", "wait_base")
                elif ci == "not_run":
                    to("merge_notes: not_run", "rerun_base")
                else:
                    # Passed, or running again: the base's older commit that passed.
                    to("merge_notes: success, merged", "merged")
            elif m == "rerun_base":
                if ci != "not_run":
                    to("rerun_not_run: again", "review")
                elif attempts < MOST or not counts:
                    to("rerun_not_run: run again", "wait_base", ci="running", attempts=min(attempts + 1, MOST + 1), asked=min(asked + 1, MOST + 1))
                else:
                    tell("rerun_not_run: used up", "wait_base_told")
            elif m == "wait_base":
                if ci != "not_run":
                    to("base.checks passed", "review")
                else:
                    to("base.checks not_run", "rerun_base")
            elif m == "wait_base_told":
                if goes_on and ci != "not_run":
                    to("base.checks passed", "review")
            elif m == "held":
                to("the person lifts the hold: asked again", "rerun_base")
        return out

    def invariant(s):
        ci, attempts, asked, recorded, told, bad_merge, early, matters = s
        if asked > MOST:
            return "R1: the factory asked for more re-runs of one commit than the most"
        if told > 1 or matters.count("held") > 1:
            return "R2: the person told more than once, or more than one matter held"
        if bad_merge:
            return "R3: merged while the base's checks did not run"
        if early:
            return "R4: the person told before the re-runs were used up"
        waiting = [m for m in matters if m in ("wait_base", "wait_base_told")]
        if waiting and ci == "passed" and not any(l.startswith("base.checks passed") for l, _ in actions(s)):
            return "R5: the base passes, and a waiting matter cannot go on"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("The factory asks again for checks that did not run, then tells once; nothing is merged meanwhile")
    for name, variant in [
        ("GitHub's count not read", dict(counts=False)),
        ("no record of what was told", dict(once=False)),
        ("not run taken as passed", dict(apart=False)),
        ("not run taken as a failure (before this change)", dict(asks_first=False)),
        ("wait_base_told never goes on", dict(goes_on=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("the process and the connector as declared", check(*model()))
    sys.exit(0 if ok else 1)
