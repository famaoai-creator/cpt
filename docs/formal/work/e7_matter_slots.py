"""E7: `exclusive` with `slots` (src/matter.rs `full`, `tick_one`): at most `slots` active
matters of a process are in the states of one key at once, including matters that open
into a start state of the key.

Steps (each a `cpt matter tick` step under the compartment's matter lock, so atomic):
  open:   an item opens a matter in the start state (in the key).
  move:   a matter moves along an edge: start -> mid (both in the key) or mid -> out
          (outside the key: a final state, or a state of no key).
  leave:  a matter is abandoned or dropped (a person, any time).
Two ticks may run one after the other in any order (the lock makes them serial); the
counting is over every state of the key, not only the one entered.

Invariant: at most SLOTS matters in the key's states.

Known-bad variants: an open that does not check the start state (the code before E7), and
a count over the entered state only (not the key's other states).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

SLOTS = 2
ITEMS = 4
KEY = ("start", "mid")


def model(open_checks=True, count_key=True):
    # state: (items still waiting, tuple of matter states)
    init = (ITEMS, ())

    def inside(ms, to, skip=None):
        ids = [i for i, m in enumerate(ms) if i != skip]
        if count_key:
            return sum(1 for i in ids if ms[i] in KEY)
        return sum(1 for i in ids if ms[i] == to)

    def actions(s):
        waiting, ms = s
        out = []
        if waiting and (not open_checks or inside(ms, "start") < SLOTS):
            out.append(("open", (waiting - 1, ms + ("start",))))
        for i, m in enumerate(ms):
            def go(to, label):
                out.append((f"m{i + 1}: {label}", (waiting, ms[:i] + (to,) + ms[i + 1:])))
            if m == "start" and inside(ms, "mid", skip=i) < SLOTS:
                go("mid", "moves to mid")
            if m == "mid":
                go("out", "moves out of the key")
            if m in KEY:
                go("dropped", "dropped by a person")
        return out

    def invariant(s):
        n = sum(1 for m in s[1] if m in KEY)
        return f"{n} matters in the key's states (slots {SLOTS})" if n > SLOTS else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E7 cpt matter slots: at most `slots` matters in a key's states")
    ok &= not report("open without the start state's check (expect a counterexample)", check(*model(open_checks=False)))
    ok &= not report("count the entered state only (expect a counterexample)", check(*model(count_key=False)))
    ok &= report("open and move check the key's count", check(*model()))
    sys.exit(0 if ok else 1)
