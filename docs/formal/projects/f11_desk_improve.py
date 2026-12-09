"""F11: the desk's improvement loop (projects/desk/src/main.rs, `improve`, `ask_change`).

Two ticks may run at once (a lane that ran out, as in F8). Each tick, per recipe, one store
transaction per step:

  look:   reads whether a change of the recipe waits (outcome IS NULL)   -> a snapshot
  ask:    if none waited in its snapshot: ONE transaction of
            INSERT improvement ... WHERE NOT EXISTS (waiting change of the recipe)  (expect 1)
            INSERT the improver's thread                                           (expect 1)
  settle: once the thread is done: settled = 1, since_line = now   (WHERE settled = 0)
  judge:  once settled and enough works since: outcome = kept|worse (WHERE outcome IS NULL),
          and a line for the coordinator

Invariants:
  * at most one change of a recipe waits at once (one improver thread per recipe);
  * no improvement without its thread, no improver thread without its improvement;
  * a change is judged once (one outcome, one line for the coordinator);
  * a change is judged only on works opened after it settled.

The loop over time (`cycle_model`): one recipe, any judgment (kept or worse) each time, a
poor recipe asked again in a later tick. Invariants: at most MAX_ATTEMPTS improvements are
asked of a recipe, and once an undo did not help, nothing more is asked (the recipe is
stopped and goes to the person). Known-bad: no cap (the first version: improve, worse, undo,
improve again, forever), and an undo that did not help not stopping it.

Known-bad variants: the insert without NOT EXISTS (two ticks that both looked ask twice), the
thread in a transaction of its own (killed between: a thread with no record), the judgment
without `outcome IS NULL` (two ticks judge it twice), judged before it settled.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TICKS = ("T1", "T2")


def model(not_exists=True, one_tx=True, judge_once=True, wait_settle=True):
    # changes: tuple of (thread, settled, outcome, works_before_settle_counted)
    # threads: number of improver threads; lines: lines told; works: works opened so far
    # ticks: (pc, snapshot)
    init = ((), 0, 0, tuple(("look", None) for _ in TICKS), False)

    def actions(s):
        changes, threads, lines, ticks, thread_done = s
        out = []
        waiting = [i for i, c in enumerate(changes) if c[2] is None]
        if changes and not thread_done:
            out.append(("the improver thread finishes", (changes, threads, lines, ticks, True)))
        for k, name in enumerate(TICKS):
            pc, snap = ticks[k]

            def go(new, label, changes2=changes, threads2=threads, lines2=lines):
                t2 = ticks[:k] + (new,) + ticks[k + 1:]
                out.append((f"{name}: {label}", (changes2, threads2, lines2, t2, thread_done)))

            if pc == "look":
                go(("ask", bool(waiting)), "looks: a change waits" if waiting else "looks: none waits")
            elif pc == "ask":
                if snap:
                    go(("judge", None), "a change waits: asks nothing")
                elif not_exists and waiting:
                    go(("judge", None), "insert finds one waiting: nothing kept")
                elif one_tx:
                    go(("judge", None), "asks: improvement + thread", changes2=changes + ((1, False, None, False),), threads2=threads + 1)
                else:
                    go(("thread", None), "asks: improvement", changes2=changes + ((1, False, None, False),))
            elif pc == "thread":
                go(("judge", None), "opens the thread", threads2=threads + 1)
                go(("killed", None), "killed before opening the thread")
            elif pc == "judge":
                for i in waiting:
                    thread, settled, outcome, early = changes[i]
                    if not settled and thread_done:
                        c2 = changes[:i] + ((thread, True, None, early),) + changes[i + 1:]
                        go(("judge", None), "settles the change", changes2=c2)
                    if settled or not wait_settle:
                        c2 = changes[:i] + ((thread, settled, "kept", not settled),) + changes[i + 1:]
                        go(("done", None), "judges the change", changes2=c2, lines2=lines + 1)
                # judging with a stale read: the outcome IS NULL check missing
                if not judge_once:
                    for i, c in enumerate(changes):
                        if c[2] is not None and c[1]:
                            go(("done", None), "judges it again (stale read)", lines2=lines + 1)
                go(("done", None), "nothing to judge now")
        return out

    def invariant(s):
        changes, threads, lines, ticks, thread_done = s
        waiting = sum(1 for c in changes if c[2] is None)
        if waiting > 1:
            return f"{waiting} changes of the recipe wait at once"
        midway = any(t[0] == "thread" for t in ticks)
        if threads != len(changes) and not midway:
            return f"{len(changes)} improvements, {threads} improver threads"
        judged = sum(1 for c in changes if c[2] is not None)
        if lines > judged:
            return f"{lines} lines for {judged} judged changes"
        if any(c[3] for c in changes):
            return "judged on works opened before it settled"
        return None

    return init, actions, invariant


MAX_ATTEMPTS = 3


def cycle_model(cap=True, stop_on_failed_undo=True):
    # (attempts, waiting kind or None, stopped, asked after a failed undo)
    init = (0, None, False, False)

    def actions(s):
        attempts, waiting, stopped, after_stop = s
        out = []
        if waiting == "improve":
            out.append(("judged kept", (attempts, None, stopped, after_stop)))
            out.append(("judged worse: an undo opens in the same transaction", (attempts, "undo", stopped, after_stop)))
        elif waiting == "undo":
            out.append(("undo judged kept", (attempts, None, stopped, after_stop)))
            out.append(("undo judged worse", (attempts, None, stopped or stop_on_failed_undo, after_stop or not stop_on_failed_undo)))
        elif not stopped:
            if attempts < MAX_ATTEMPTS or not cap:
                if attempts <= MAX_ATTEMPTS:  # keep the search finite; one past the cap is enough to see it
                    out.append(("a later tick asks an improvement", (attempts + 1, "improve", stopped, after_stop and True)))
            else:
                out.append(("out of attempts: stopped, the person is told", (attempts, None, True, after_stop)))
        return out

    def invariant(s):
        attempts, waiting, stopped, after_stop = s
        if attempts > MAX_ATTEMPTS:
            return f"{attempts} improvements asked of one recipe"
        if after_stop and waiting == "improve":
            return "an improvement asked after an undo did not help"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("F11 cpt-desk improvement loop: one waiting change per recipe, with its thread, judged once, after it settled")
    ok &= not report("insert without NOT EXISTS (expect a counterexample)", check(*model(not_exists=False)))
    ok &= not report("thread in a transaction of its own (expect a counterexample)", check(*model(one_tx=False)))
    ok &= not report("judgment without outcome IS NULL (expect a counterexample)", check(*model(judge_once=False)))
    ok &= not report("judged before it settled (expect a counterexample)", check(*model(wait_settle=False)))
    ok &= report("improve and ask_change as in cpt-desk", check(*model()))
    ok &= not report("over time, no cap on attempts (expect a counterexample)", check(*cycle_model(cap=False)))
    ok &= not report("over time, a failed undo does not stop it (expect a counterexample)", check(*cycle_model(stop_on_failed_undo=False)))
    ok &= report("over time, as in cpt-desk: at most 3 attempts, stopped after a failed undo", check(*cycle_model()))
    sys.exit(0 if ok else 1)
