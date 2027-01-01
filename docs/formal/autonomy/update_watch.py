"""An installed update is watched until its loops ran well, and put back if they do not.

Code: src/update.rs `install` (`rehearse`, `Watched::begin` before `swap`), `waits_for_person`;
  src/update/rehearse.rs `rehearse`; src/update/watch.rs `settle`, `judge`, `undo`;
  src/cli/update.rs `update_run` (`settle` first, held or not); src/loops.rs `lock_all`, `run`
Property: B (a bad one does not stay) an update that is settled and bad is not in place; U (one
  at a time) no other build goes in while one is unsettled; L (no run half old, half new) a loop's
  run ends on the version it started on; G (a good one stays) a build whose loops run is never put
  back, though the OS refused one start of it; R (never by a rule alone) a build that would do
  what the one in place would not goes in only by the person; N (it can settle) from every state
  there is a way to one where nothing is unsettled
Result: holds in every reachable state (running it prints how many). Each known-bad variant gives
  a counterexample

Processes, interleaved at every step:
  Upd   `cpt update run`, started again and again, by a rule or the person. It settles what is
        unsettled first; then skips while held; else rehearses, writes down what is watched,
        swaps, and settles: well, or held and then put back. It can be cut (a signal, a
        restart) between any two steps.
  Loop  the OS starts a run (refused once at most after a swap), which reads the version at its
        start and at its end and ends well only on a version that works.
  Time  the watch ends only after the loop had two turns (`2 * every <= watch`).

Builds: good; bad (passes its checks, its loop fails); new (good, but does what the one in place
  would not).

Limits: one loop stands for all. What the loops' runs do, and holds cpt puts, count as "the loop
  fails". A build is judged by what it does within the watch: a fault that shows later is not
  seen. Records written by the new version stay when it is put back.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

BUILDS = ("good", "bad", "new")
TRIES = 3


def model(late_note=False, held_first=False, no_settle=False, no_lock=False, first_failure=False, rule_takes_new=False):
    # (version in place, before, unsettled, held, updater's step, its build, taken by the person,
    #  loop's run (version at its start), turns since the swap, refused a start, ran well, tries, bad)
    F = ("ver", "prev", "open", "held", "upc", "build", "person", "run", "turns", "refused", "well", "tries", "bad")
    init = ("v1", None, False, False, "idle", None, False, None, 0, False, False, 0, "")

    def works(v):
        return v != "bad"

    def actions(s):
        d = dict(zip(F, s))
        if d["bad"]:
            return []

        def st(**k):
            return tuple({**d, **k}[f] for f in F)

        out = []
        # the loop
        if d["run"] is None and d["turns"] < 2 and (no_lock or d["upc"] != "undo"):
            out.append((f"L: start a run on {d['ver']}", st(run=d["ver"])))
            if d["open"] and not d["refused"]:
                out.append(("L: the OS refuses the start", st(refused=True, turns=d["turns"] + 1)))
        elif d["run"] is None and (no_lock or d["upc"] != "undo"):
            out.append((f"L: start a run on {d['ver']}", st(run=d["ver"])))
        elif d["run"] is not None:
            why = "" if d["run"] == d["ver"] else f"L: a run started on {d['run']} and ended on {d['ver']}"
            out.append((f"L: the run ends {'well' if works(d['run']) else 'in error'}",
                        st(run=None, turns=min(2, d["turns"] + 1), well=works(d["run"]), bad=why)))
        free = d["run"] is None or no_lock
        # the updater
        if d["upc"] == "idle":
            if held_first and d["held"]:
                pass
            elif d["open"] and not no_settle:
                out.append(("U: settle what is unsettled", st(upc="watch")))
            elif not d["held"] and d["tries"] < TRIES:
                for b in BUILDS:
                    for person in (False, True):
                        if b == d["ver"]:
                            continue
                        if b == "new" and not person and not rule_takes_new:
                            continue  # rehearsed: it waits for the person, nothing is swapped
                        why = "R: a rule took in what only the person may" if b == "new" and not person else ""
                        out.append((f"U: {'the person' if person else 'a rule'} decides on the {b} build",
                                    st(upc="note", build=b, person=person, tries=d["tries"] + 1, bad=why)))
            if d["held"]:
                out.append(("P: the person lifts the hold", st(held=False)))
        elif d["upc"] == "note" and free:
            # under every loop's lock: written down, then swapped; the lock is let go after
            mid = dict(ver=d["build"], prev=d["ver"], turns=0, refused=False, well=False)
            if d["open"]:
                mid["bad"] = "U: another build goes in while one is unsettled"
            out.append(("U: write down what is watched, swap", st(upc="late" if late_note else "watch", open=not late_note, **mid)))
        elif d["upc"] == "late":
            out.append(("U: write down what is watched, after the swap", st(upc="watch", open=True)))
        elif d["upc"] == "watch":
            over = d["turns"] >= 2 and d["run"] is None
            if d["well"]:
                out.append(("U: the loop ran well: settled", st(upc="idle", open=False)))
            elif over or (first_failure and d["turns"] >= 1):
                if free:
                    out.append(("U: no good run: hold", st(upc="undo", held=True)))
        elif d["upc"] == "undo":
            why = f"G: the {d['ver']} build was put back" if works(d["ver"]) else ""
            out.append(("U: put the one before back", st(upc="idle", open=False, ver=d["prev"], bad=why)))
        if d["upc"] in ("note", "late", "watch", "undo"):
            out.append(("U: cut", st(upc="idle", build=None)))
        return out

    def invariant(s):
        d = dict(zip(F, s))
        if d["bad"]:
            return d["bad"]
        if d["ver"] == "bad" and not d["open"] and d["upc"] in ("idle",):
            return "B: a bad build stays, and nothing watches it"
        return None

    return init, actions, invariant


def can_settle(init, actions, _, name="N"):
    """N: every reachable state can reach one where nothing is unsettled, without the person."""
    seen, todo, back = {init}, [init], {}
    while todo:
        s = todo.pop()
        for step, t in actions(s):
            if not step.startswith("P:"):
                back.setdefault(t, set()).add(s)
            if t not in seen:
                seen.add(t)
                todo.append(t)
    good = {s for s in seen if not s[2]}
    todo = list(good)
    while todo:
        for p in back.get(todo.pop(), ()):
            if p not in good:
                good.add(p)
                todo.append(p)
    stuck = seen - good
    print(f"  {'OK  ' if not stuck else 'FAIL'} {name}: of {len(seen)} states, {len(stuck)} cannot settle" + (f", for example {sorted(map(str, stuck))[0]}" if stuck else ""))
    return not stuck


if __name__ == "__main__":
    ok = True
    print("An installed update is watched until its loops ran well, or put back")
    ok &= report("as written: B, U, L, G, R", check(*model()))
    ok &= can_settle(*model())
    ok &= not report("written down after the swap (expect B)", check(*model(late_note=True)))
    ok &= not report("another build without settling the last one (expect U)", check(*model(no_settle=True)))
    ok &= not can_settle(*model(held_first=True), "skipped while held before it is settled (expect N)")
    ok &= not report("put back without the loops' locks (expect L)", check(*model(no_lock=True)))
    ok &= not report("put back at the first failure (expect G)", check(*model(first_failure=True)))
    ok &= not report("a rule takes in what only the new one would do (expect R)", check(*model(rule_takes_new=True)))
    sys.exit(0 if ok else 1)
