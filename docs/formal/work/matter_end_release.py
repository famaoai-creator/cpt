"""An ended matter releases its working tree once, losing nothing uncommitted; a release that
answered an error is asked again after the hold it caused is lifted; a matter that finds every
tree in use waits, not held, and goes on once one is free.

Code: src/matter.rs `tick_one` (the ended matters' sweep), `on_end`, `again_due`,
  `do_already_asked` (`any_effect_on_error`), `do_blocked`, `unheld_after`; src/act.rs
  `matter_allows`; kits/software-factory/bin/dev-mcp.py `release`, `save_uncommitted`,
  `workspace`; kits/software-factory/processes/develop.toml `end`, `wait_tree`
Property: what a tree holds uncommitted is in its saved patch whenever the tree is removed (R1);
  the end write is answered without an error at most once a matter (R2); a matter that found
  every tree in use is never held for it (R3); once the tick has nothing left to do for an ended
  matter that is not held, it keeps no tree (R4); an end write that answered an error is asked
  again only after a hold lifted since that answer (R5)
Result: holds in all reachable states (running it prints how many). Each of the six known-bad
  variants gives a counterexample: the code before the retry (an errored, irreversible end write
  never asked again) breaks R4 (error, hold, unhold, and the tree stays for good)

State: matter A (has a tree: active or ended, its tree absent, clean or holding uncommitted
changes, whether a patch saved them, how many times its end write was answered without error,
whether it is held, whether the place to save a patch is missing, whether its last answer was an
error and whether a hold was lifted since) and matter B (wants a tree: prepare, wait_tree with or
without its again_after passed, has its tree, or held). One tree at most (DEV_MCP_MAX_TREES = 1).

Steps:
  A's implementer writes in its tree; A ends (a final state, or abandoned); the person holds or
  lifts the hold of A; the person fixes the cause of an error (sets DEV_MCP_KEPT).
  tick:  A ended, not held: its end answered an error with no unhold since: A is held (do_blocked).
         Else, its end not yet answered without error, and not errored or unheld since: cpt asks
         for dev:release. With uncommitted changes and no place to save them it answers an error
         and removes nothing; else it saves what is uncommitted, then removes the tree.
         B in prepare, or in wait_tree with its time passed: dev:workspace. Every tree in use:
         `full`, B waits (wait_tree) and its time starts again; else B has its tree.
  time:  B's again_after passes.

Known-bad variants: the release removes without saving (R1, as dev:release did before); the end
write asked at every tick, not once (R2); the limit answered as an error, so cpt holds the matter
(R3, as before); no end write, only tidy removes a tree (R4: an abandoned matter's tree stays, as
m1, m3, m5 and m36 did, and B asks for ever); an errored end never asked again, as a state's
irreversible `do` (R4); an errored end asked again at the next tick, with no hold (R5).

Limits: one tree and two matters. The decision on the write (a rule or the person) is taken to be
made at once; a release waiting in cpt queue is a tick that has not happened yet. tidy (a merged or
closed pull request) removes a tree before its matter ends, and is the clean case of the release.
An answer whose outcome is unknown is not modelled: it is never asked again by itself (as a `do`).
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from explore import check, report  # noqa: E402

ABSENT, CLEAN, DIRTY = "absent", "clean", "dirty"


def model(save=True, once=True, wait=True, end=True, retry=True, early=False):
    # A: (ended, tree, saved, asks, held, lost, broken, errored, unheld, rushed); B: state, due
    init = ((False, CLEAN, False, 0, False, False, True, False, False, False), "prepare", False)

    def a_ticks(s):
        (ended, tree, saved, asks, held, lost, broken, errored, unheld, rushed), b, due = s
        if not (end and ended and not held):
            return []
        if errored and not unheld and not early:
            a = (ended, tree, saved, asks, True, lost, broken, errored, unheld, rushed)
            return [("tick: A's end answered an error: A is held", (a, b, due))]
        # asks < 2 bounds the variant that asks at every tick: a second ask is its counterexample.
        may = (asks == 0 or not once) and asks < 2 and (not errored or (retry and (unheld or early)))
        if not may:
            return []
        now_rushed = rushed or (errored and not unheld)
        if save and broken and tree == DIRTY:
            a = (ended, tree, saved, asks, held, lost, broken, True, False, now_rushed)
            return [("tick: A's dev:release answers an error, nothing removed", (a, b, due))]
        keeps = tree != DIRTY or save
        a = (ended, ABSENT, saved or (tree == DIRTY and save), asks + 1, held, lost or not keeps, broken, False, False, now_rushed)
        return [("tick: A's end asks for dev:release", (a, b, due))]

    def ticks(s):
        (_, tree, *_), b, due = s
        out = a_ticks(s)
        if b == "prepare" or (b == "wait" and due):
            if tree != ABSENT:
                out.append(("tick: B's workspace answers full", (s[0], "wait" if wait else "held", False)))
            else:
                out.append(("tick: B's workspace makes its tree", (s[0], "tree", False)))
        if b == "wait" and not due:
            out.append(("time: B's again_after passes", (s[0], b, True)))
        return out

    def actions(s):
        (ended, tree, saved, asks, held, lost, broken, errored, unheld, rushed), b, due = s
        out = list(ticks(s))
        if not ended and tree == CLEAN:
            out.append(("A's implementer writes", ((ended, DIRTY, saved, asks, held, lost, broken, errored, unheld, rushed), b, due)))
        if not ended:
            out.append(("A ends (done, dropped or abandoned)", ((True, tree, saved, asks, held, lost, broken, errored, unheld, rushed), b, due)))
        if held:
            out.append(("the person lifts A's hold", ((ended, tree, saved, asks, False, lost, broken, errored, unheld or errored, rushed), b, due)))
        else:
            out.append(("the person holds A", ((ended, tree, saved, asks, True, lost, broken, errored, unheld, rushed), b, due)))
        if broken:
            out.append(("the person sets DEV_MCP_KEPT", ((ended, tree, saved, asks, held, lost, False, errored, unheld, rushed), b, due)))
        return out

    def invariant(s):
        (ended, tree, _, asks, held, lost, _, _, _, rushed), b, due = s
        if lost:
            return "R1: a tree was removed with changes never committed and no patch"
        if asks > 1:
            return "R2: the end write was answered without an error more than once"
        if b == "held":
            return "R3: the matter that found every tree in use was held"
        # The tick has nothing left to do for A (B may go on asking, every again_after).
        if not a_ticks(s) and ended and not held and tree != ABSENT:
            return "R4: the tick has nothing left to do and an ended matter keeps its tree"
        if rushed:
            return "R5: an end write that answered an error was asked again with no hold lifted since"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("An ended matter releases its tree once, losing nothing; a matter waits for a free tree")
    for name, variant in [
        ("removed without saving", dict(save=False)),
        ("end asked at every tick", dict(once=False)),
        ("the limit answered as an error", dict(wait=False)),
        ("no end write, only tidy", dict(end=False)),
        ("an errored end never asked again (before the retry)", dict(retry=False)),
        ("an errored end asked again with no hold", dict(early=True)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("the release and the wait as written", check(*model()))
    sys.exit(0 if ok else 1)
