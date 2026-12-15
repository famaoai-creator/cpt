"""A waiting write never starts once its matter has left the stay that asked for it, and is closed then.

Code: src/act.rs `close_if_left`, `deliver`, `refuse`, `still_asked`; src/cli/matters.rs
  `acts_tick` and `cpt act deliver`; src/queue.rs `decide`; crates/cpt-work/src/matter.rs
  `left_behind`; src/matter.rs `lock` (the matters' lock, held by every move and by a delivery
  until its write is recorded as executing)
Property: no write starts (executing) while its matter is outside the stay of the state that
  asked for it: moved to another state, back in the same state for a new stay, or ended (R1);
  once nothing more can happen, no write its matter left behind is still waiting (R2)
Result: holds in every reachable state (running it prints how many). Each of the three
  known-bad variants gives a counterexample

State: where the matter is (`a`: the stay that asked for the write; `b`: another state; `a2`: the
same state entered again; `ended`), the write's fate (pending, executing, done, withdrawn, closed),
where cpt's tick is, where the person is, and whether the write started outside its stay.

Steps:
  matter:  moves a -> b | ended, b -> a2 | ended, a2 -> ended, each under the matters' lock.
  tick:    a pending write its matter left is closed; else its key is turned (it says OK here,
           the worst case), then the write is delivered.
  person:  at any time delivers the waiting write or withdraws it (once).
  deliver: under the matters' lock: a write its matter left is closed; one still asked for is
           recorded as executing; then, after the lock, the call is made.

Known-bad variants: the check and the start not under the matters' lock (the matter moves in
between: R1); the check that the matter is active and lists the action, not that it is the same
stay (R1: a write of an earlier stay is made in a later one); no closing, the tick only leaving
it (R2: the write waits for a decision nobody will make, as cpt did before).

Limits: one write, one tick and one decision of the person's. What the key reads, holds, and the
fates' own lock (see act_refused) are outside the model.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MOVES = {"a": ("b", "ended"), "b": ("a2", "ended"), "a2": ("ended",), "ended": ()}


def model(locked=True, same_stay=True, closes=True):
    # (matter, fate, tick, person, started_outside)
    init = ("a", "pending", "start", "idle", False)

    def still_asked(matter):
        return matter == "a" if same_stay else matter != "ended"

    def actions(s):
        matter, fate, tick, person, outside = s
        out = []

        def go(label, **new):
            v = dict(matter=matter, fate=fate, tick=tick, person=person, outside=outside)
            v.update(new)
            out.append((label, tuple(v.values())))

        def deliver(who, phase, done):
            """`who`'s delivery from `phase`: the steps it may take, ending in `done`."""
            if phase == "deliver":
                if fate != "pending":
                    go(f"{who} finds it decided already", **{who: done})
                elif closes and matter != "a":
                    go(f"{who} finds its matter left it: closed", fate="closed", **{who: done})
                elif not still_asked(matter):
                    go(f"{who} is refused; it still waits", **{who: done})
                elif locked:
                    # The check and the start in one step: no matter moves under the lock.
                    go(f"{who} starts it", fate="executing", outside=outside or matter != "a", **{who: "calling"})
                else:
                    go(f"{who} checks it is still asked for", **{who: "checked"})
            elif phase == "checked":
                if fate == "pending":
                    go(f"{who} starts it", fate="executing", outside=outside or matter != "a", **{who: "calling"})
                else:
                    go(f"{who} finds it decided already", **{who: done})
            elif phase == "calling":
                go(f"{who}'s call is made", fate="done", **{who: done})

        # The matter moves, at any time but within a delivery's locked step (its check and start).
        for to in MOVES[matter]:
            go(f"the matter goes to {to}", matter=to)
        # cpt's tick.
        if tick == "start":
            if fate != "pending":
                go("the tick finds nothing waiting", tick="end")
            elif closes and matter != "a":
                go("the tick closes it: its matter left it", fate="closed", tick="end")
            elif still_asked(matter):
                go("the tick turns the key, which says OK", tick="deliver")
            else:
                go("the tick leaves it waiting", tick="end")
        elif tick != "end":
            deliver("tick", tick, "end")
        # The person.
        if person == "idle":
            if fate == "pending":
                go("the person delivers it", person="deliver")
                go("the person withdraws it", fate="withdrawn", person="end")
        elif person != "end":
            deliver("person", person, "end")
        return out

    def invariant(s):
        matter, fate, tick, person, outside = s
        if outside:
            return "R1: the write started while its matter was outside the stay that asked for it"
        if fate == "pending" and matter != "a" and not actions(s):
            return "R2: a write its matter left behind still waits, and nothing will end it"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A waiting write never starts once its matter has left the stay that asked for it, and is closed then")
    for name, variant in [
        ("the check and the start not under the matters' lock", dict(locked=False)),
        ("only that the matter is active, not the same stay", dict(same_stay=False, closes=False)),
        ("no closing: the tick only leaves it", dict(closes=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**variant)))
    ok &= report("as cpt does it", check(*model()))
    sys.exit(0 if ok else 1)
