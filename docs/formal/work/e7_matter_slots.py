"""E7: `exclusive` with `slots` (crates/cpt-work/src/matter.rs `full`; src/matter.rs `waiters`,
`tick_one`): at most `slots` active matters of a process are in the states of one key at once,
including matters that open into a start state of the key; a matter under way that waits to come
back into the key is not passed by new items or by matters that began waiting after it.

Steps (each a `cpt matter tick` step under the compartment's matter lock, so atomic):
  open:   an item opens a matter in the start state (in the key).
  move:   a matter moves along an edge: start -> mid (both in the key) or mid -> out
          (outside the key).
  cause:  a matter outside the key gets its cause to come back (CI failed): it is a waiter.
  back:   a waiter enters the start state again (once per matter, as `max_visits` bounds it).
  end:    a matter outside the key ends (done).
  leave:  a matter is dropped by a person, any time.
Two ticks may run one after the other in any order (the lock makes them serial); the
counting is over every state of the key, not only the one entered. Waiters are ordered by
when they entered the state outside the key (`entered_seq`).

Invariants:
  - at most SLOTS matters in the key's states;
  - no open and no come-back takes a place while a waiter that waited longer is left
    without one (counted: inside + waiters ahead must stay below SLOTS);
  - while matters are in the key, one of them can move on (a person's drop not counted):
    a matter moving inside the key never waits for a waiter, so two matters never wait
    for each other's place.

Known-bad variants: an open that does not check the start state (the code before E7), a
count over the entered state only, an open that does not yield to waiters (the code before
the come-back order), waiters that do not yield to those that waited longer, and a move
inside the key that also yields to waiters (two matters block each other).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ITEMS = 3
KEY = ("start", "mid")


def model(slots=2, open_checks=True, count_key=True, open_yields=True, older_first=True, inner_yields=False):
    # state: (items still waiting, matters as (state, came back), matters outside the key in
    # the order they left it, why a waiter was passed or None)
    init = (ITEMS, (), (), None)

    def inside(ms, to, skip=None):
        ids = [i for i, m in enumerate(ms) if i != skip]
        if count_key:
            return sum(1 for i in ids if ms[i][0] in KEY)
        return sum(1 for i in ids if ms[i][0] == to)

    def ahead(ms, order, who=None):
        # Waiters that left the key before `who` (all of them for an item not yet opened).
        n = 0
        for j in order:
            if j == who:
                break
            n += ms[j][0] == "ready"
        return n

    def actions(s):
        waiting, ms, order, passed = s
        out = []

        def put(label, ms2, order2=order, why=passed):
            out.append((label, (waiting if not label == "open" else waiting - 1, ms2, order2, why)))

        def go(i, to, label, order2=order, back=None, why=passed):
            b = ms[i][1]
            put(f"m{i + 1}: {label}", ms[:i] + ((to, b if back is None else back),) + ms[i + 1:], order2, why)

        if waiting:
            room = inside(ms, "start") + (ahead(ms, order) if open_yields else 0) < slots
            if not open_checks or room:
                left = ahead(ms, order)
                why = passed or (f"an item opened while {left} waiter(s) had no place" if inside(ms, "start") + left >= slots else None)
                put("open", ms + (("start", False),), order, why)
        for i, (m, back) in enumerate(ms):
            if m == "start":
                yields = ahead(ms, order) if inner_yields else 0
                if inside(ms, "mid", skip=i) + yields < slots:
                    go(i, "mid", "moves to mid")
            if m == "mid":
                go(i, "out", "moves out of the key", order + (i,))
            if m == "out" and not back:
                go(i, "ready", "its cause to come back is recorded")
            if m == "out":
                go(i, "done", "ends", tuple(j for j in order if j != i))
            if m == "ready":
                n = inside(ms, "start")
                older = ahead(ms, order, i)
                if n + (older if older_first else 0) < slots:
                    why = passed or (f"m{i + 1} came back past {older} waiter(s) that waited longer" if n + older >= slots else None)
                    go(i, "start", "comes back", tuple(j for j in order if j != i), True, why)
            if m in KEY or m in ("out", "ready"):
                go(i, "dropped", "dropped by a person", tuple(j for j in order if j != i))
        return out

    def invariant(s):
        waiting, ms, order, passed = s
        n = sum(1 for m in ms if m[0] in KEY)
        if n > slots:
            return f"{n} matters in the key's states (slots {slots})"
        if passed:
            return passed
        moving = [a for a, _ in actions(s) if a.endswith(("moves to mid", "moves out of the key"))]
        if n and not moving:
            return "matters in the key and none can move on: they wait for each other's place"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E7 cpt matter slots: at most `slots` matters in a key's states, waiters first")
    ok &= not report("open without the start state's check (expect a counterexample)", check(*model(open_checks=False)))
    ok &= not report("count the entered state only (expect a counterexample)", check(*model(count_key=False)))
    ok &= not report("open does not yield to waiters (expect a counterexample)", check(*model(open_yields=False)))
    ok &= not report("waiters do not yield to older ones (expect a counterexample)", check(*model(older_first=False)))
    ok &= not report("a move inside the key yields to waiters (expect a counterexample)", check(*model(slots=1, inner_yields=True)))
    for n in (1, 2):
        ok &= report(f"open and move check the key's count and the waiters (slots {n})", check(*model(slots=n)))
    sys.exit(0 if ok else 1)
