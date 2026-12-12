"""E15: the software factory follows its pull request's CI (kits/software-factory:
processes/develop.toml from `publish` on, `rerun_failed` and `publish` in bin/dev-mcp.py).

State: where the matter is, how often it entered `implement`, what GitHub says of the pull
request's newest commit, how often that commit's failed jobs were run again, and whether
ci_notes told the implementer of this very commit.

Steps:
  github:     a pending check ends (passed, failed), or a merge of another pull request makes
              this one conflict, at any time.
  cpt:        the edges of develop.toml; the source says nothing while checks are pending.
  implement:  the implementer changes the code, or changes nothing and says the failure is
              not its change's. Its way to the pull request is one step: verify and check are
              taken as passing there (their own loops go through implement as well).
  verify:     a pull request in conflict: the change is brought onto the newest base, which
              either merges (a new commit is published) or conflicts (the implementer's).
  person:     declines or allows the re-run, moves a matter on, merges.

Invariants:
  C1: implement is entered at most MAX times, whatever CI says.
  C2: the failed jobs of one commit are run again at most once.
  C3: a re-run is asked for only of a commit known to have failed.
Besides: from every reachable state the matter can still end (a person can always finish).

Known-bad variants: a round caused by CI that is not counted (C1), a re-run that does not look
at the attempts (C2), a publish that takes "not caused" without CI's word for this commit (C3),
and no state where a person takes over (a matter whose rounds are used up cannot follow the
merge of its pull request any more).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX = 5


def model(counted=True, once=True, known=True, person=True):
    # (state, visits of implement, CI's word, re-runs of this commit, told of this commit)
    init = ("implement", 1, "pending", 0, False)

    def actions(s):
        at, visits, ci, reruns, told = s
        out = []

        def go(label, to=at, ci=ci, reruns=reruns, told=told, visits=visits):
            out.append((label, (to, visits, ci, reruns, told)))

        def enter(label, by_ci, **more):
            if visits < MAX or (by_ci and not counted):
                go(label, "implement", visits=min(visits + 1, MAX + 1), **more)
            # else cpt holds the matter where it is: only a person moves it.

        if at == "done":
            return out
        if at != "implement" or visits > 1:  # a pull request is open
            if ci == "pending":
                go("CI passes", ci="passed")
                go("CI fails", ci="failed")
            if ci != "conflict":
                go("another pull request is merged: conflict", ci="conflict")
        if at == "implement":
            go("changes the code, published", "review", ci="pending", reruns=0, told=False)
            if told or not known:
                go("changes nothing, says why", "rerun")
            else:
                enter("changes nothing: nothing to publish", False)
        elif at == "review":
            if ci == "failed":
                go("source: failed", "read_ci")
            if ci == "conflict":
                go("source: conflict", "verify")
            enter("the reviewer asks for changes", False)
            go("the person merges", "done")
        elif at == "read_ci":
            if ci == "failed":
                enter("ci_notes", True, told=True)
            else:
                go("ci_notes: nothing fails any more", "review")
            if person:
                go("the person takes over", "wait_person")
        elif at == "verify":
            go("merges with the newest base, published", "review", ci="pending", reruns=0, told=False)
            enter("conflicts with the newest base", True, told=False)
            if person:
                go("the person takes over", "wait_person")
        elif at == "rerun":
            if ci == "failed" and (reruns == 0 or not once):
                go("the failed jobs run again", "review", ci="pending", reruns=min(reruns + 1, 2))
            elif not known and ci != "failed":
                go("asked for a commit that did not fail", "unfounded")
            else:
                go("refused", "wait_person" if person else "rerun")
            if person:
                go("the person declines, and moves it", "wait_person")
            go("the person merges", "done")
        elif at == "wait_person":
            if ci == "passed":
                go("source: passed", "review")
            go("the person moves it to review", "review")
            go("the person merges", "done")
        return out

    def invariant(s):
        at, visits, _, reruns, _ = s
        if visits > MAX:
            return f"C1: implement entered more than {MAX} times"
        if reruns > 1:
            return "C2: the failed jobs of one commit run again twice"
        if at == "unfounded":
            return "C3: a re-run asked for without a failure of this commit"
        return None

    return init, actions, invariant


# What a matter cannot count on to go on: others' merges, and git settling a conflict.
LUCK = ("another pull request is merged: conflict", "merges with the newest base, published")


def stuck(init, actions):
    """The reachable states from which `done` cannot be reached any more, without luck."""
    after, todo = {}, [init]
    while todo:
        s = todo.pop()
        if s not in after:
            after[s] = [t for label, t in actions(s) if label not in LUCK]
            todo += [t for _, t in actions(s)]
    ends = {s for s in after if s[0] == "done"}
    while True:
        more = {s for s in after if s not in ends and any(t in ends for t in after[s])}
        if not more:
            return [s for s in after if s not in ends]
        ends |= more


if __name__ == "__main__":
    ok = True
    print("E15 the factory follows CI: bounded rounds, one re-run per commit")
    ok &= not report("rounds caused by CI not counted (expect a counterexample)", check(*model(counted=False)))
    ok &= not report("re-run without looking at the attempts (expect a counterexample)", check(*model(once=False)))
    ok &= not report("\"not caused\" taken without CI's word (expect a counterexample)", check(*model(known=False)))
    ok &= report("the process as declared", check(*model()))
    for name, kept, want in [("no state where a person takes over (expect stuck states)", False, False), ("the process as declared", True, True)]:
        left = stuck(*model(person=kept)[:2])
        print(f"  {'OK  ' if not left else 'FAIL'} {name}: {len(left)} states from which the matter cannot end")
        ok &= (not left) == want
    sys.exit(0 if ok else 1)
