"""A `cpt mcp` terminal's host process group ends with `cpt mcp`, however `cpt mcp` ends.

Code: src/boxed.rs `Prepared::spawn`, `Prepared::end`, `watch_group`, `Watcher`, `watch_main`,
  `sessioned`; src/terminal.rs `Terminals` (`start`, `stop`, `expire`, the drop)
Property: on every unix box kind, within one watch (the watcher's poll, 500 ms) and a tick
  after `cpt mcp` ends (normally, or killed), the terminal's host process group is empty
  (T1); the watcher signals no group but the terminal's (T2); the group lives at most its
  lifetime and one watch, whether `cpt mcp` asks or not (T3); once `cpt mcp` has ended a
  terminal, its watcher is not left a zombie of `cpt mcp`'s (T4). Only the host group: what
  a container's VM runs once the host's `container` CLI is killed is outside the model (not
  checked on a Mac).
Result: holds in every reachable state for a sessioned box (its watcher inside) and for an
  unsessioned box (a container) with the watcher joined from outside. Before, an unsessioned
  box had no watcher: a killed `cpt mcp` leaves the group running (T1) past its lifetime
  (T3). A watcher started in `cpt mcp`'s own group (the agent's) dies with it (T1), and its
  group kill would end the agent's group (T2). A start whose watcher cannot join, kept
  running anyway, is left unwatched (T1). A watcher not held, or held and not reaped, stays
  a zombie of `cpt mcp`'s (T4). The leader is not reaped while `cpt mcp` lives (a zombie
  keeps its pid and group, and the watcher sees it alive): only `Prepared::end` ends the
  group then, which the model allows at any time.

Time is in ticks; the watcher polls every WATCH ticks. `cpt mcp` may end the terminal
(`Prepared::end`) or die (killed, or its agent's group killed) at any time; the terminal's
command may end by itself, leaving its background child.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

WATCH, LIFETIME = 1, 3
HORIZON = LIFETIME + WATCH + 2


def model(kind="unsessioned", held=True, may_fail_join=True):
    """`kind`: "sessioned" (the box starts its watcher inside), "unsessioned" (the code: the
    watcher joins the group from outside; a failed join ends the command and refuses the
    start), "none" (before: an unsessioned box has no watcher), "mcp_group" (the variant: the
    watcher is started in `cpt mcp`'s group), "no_refuse" (the variant: a failed join leaves
    the command running). `held`: `Prepared` keeps the watcher and `end` reaps it."""
    # state: time, mcp ("alive", "dead"), when it died, leader ("run", "zombie", "gone"),
    #        background child ("run", "gone"), watcher ("none", "run", "zombie", "gone"),
    #        the terminal ended by `cpt mcp`, a signal hit another group
    def starts():
        if kind == "none":
            return [(0, "alive", None, "run", "run", "none", False, False)]
        out = [(0, "alive", None, "run", "run", "run", False, False)]
        if may_fail_join and kind == "unsessioned":
            # The code: the command is ended at once and the start refused.
            out.append((0, "alive", None, "gone", "gone", "none", True, False))
        if may_fail_join and kind == "no_refuse":
            out.append((0, "alive", None, "run", "run", "none", False, False))
        return out

    def reaped_by_init(mcp, x):
        """What is left of `cpt mcp`'s child `x` that ended: a zombie while it lives."""
        return "zombie" if mcp == "alive" else "gone"

    # The sessioned box's watcher is no child of `cpt mcp`'s (the box's shell started it).
    def watcher_ended(mcp):
        return "gone" if kind == "sessioned" else reaped_by_init(mcp, "watcher")

    def actions(st):
        t, mcp, died, leader, bg, w, ended, hit = st
        out = []
        if leader == "run":
            out.append(("the command ends by itself (its child runs on)", (t, mcp, died, reaped_by_init(mcp, "leader"), bg, w, ended, hit)))
        if mcp == "alive" and not ended:
            # `Prepared::end`: the group killed and its leader reaped, then the watcher
            # reaped when held. A watcher outside the group is missed by the kill.
            w2 = w
            if w == "run" and kind != "mcp_group":
                w2 = watcher_ended(mcp)
            if w2 == "zombie" and held:
                w2 = "gone"
            out.append(("cpt mcp ends the terminal (Prepared::end)", (t, mcp, died, "gone", "gone", w2, True, hit)))
        if mcp == "alive":
            # Killed, or its agent's group killed (a watcher in that group dies with it).
            # init reaps what it leaves ended.
            w2 = "gone" if (w == "zombie" or (kind == "mcp_group" and w == "run")) else w
            l2 = "gone" if leader == "zombie" else leader
            out.append(("cpt mcp dies", (t, "dead", t, l2, bg, w2, ended, hit)))
        if t < HORIZON:
            t2 = t + 1
            l2, b2, w2, h2 = leader, bg, w, hit
            # A poll: the starter gone, the leader gone (a zombie is alive), or the lifetime.
            if w == "run" and t2 % WATCH == 0 and (mcp == "dead" or leader == "gone" or t2 >= LIFETIME):
                if kind == "mcp_group":
                    # Its own group is `cpt mcp`'s (the agent's): that is what it ends.
                    h2 = True
                else:
                    l2 = reaped_by_init(mcp, "leader") if leader == "run" else leader
                    b2 = "gone"
                w2 = watcher_ended(mcp)
            out.append(("a tick", (t2, mcp, died, l2, b2, w2, ended, h2)))
        return out

    def invariant(st):
        t, mcp, died, leader, bg, w, ended, hit = st
        group_left = leader == "run" or bg == "run"
        if hit:
            return "T2: the watcher signalled a group not the terminal's"
        if mcp == "dead" and t > died + WATCH and group_left:
            return "T1: the terminal's group outlived cpt mcp by more than a watch"
        if t > LIFETIME + WATCH and group_left:
            return "T3: the terminal's group outlived its lifetime"
        if ended and mcp == "alive" and w == "zombie":
            return "T4: the ended terminal's watcher is a zombie of cpt mcp's"
        return None

    return starts(), actions, invariant


def run(name, expect_ok, **kw):
    inits, actions, invariant = model(**kw)
    ok = True
    for init in inits:
        ok &= report(f"{name} (start {inits.index(init) + 1} of {len(inits)})", check(init, actions, invariant))
    return ok if expect_ok else not ok


if __name__ == "__main__":
    good = True
    print("T1-T4 a terminal's host group ends with cpt mcp, at its lifetime, and leaves no zombie")
    good &= run("sessioned box: its watcher inside", True, kind="sessioned")
    good &= run("unsessioned box: the watcher joined from outside, held, reaped; a failed join refused", True, kind="unsessioned")
    good &= run("before: an unsessioned box has no watcher (expect T1)", False, kind="none")
    good &= run("variant: the watcher in cpt mcp's group (expect T1 or T2)", False, kind="mcp_group")
    good &= run("variant: a failed join leaves the command running (expect T1)", False, kind="no_refuse")
    good &= run("variant: the watcher not held, never reaped (expect T4)", False, kind="unsessioned", held=False)
    sys.exit(0 if good else 1)
