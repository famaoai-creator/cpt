"""E12: a hold placed while a poll hands its works on (src/handoff.rs `run_with`
(Pick::Due), `hand_one`, `hold_scopes`; src/autonomy/holds.rs `hold`, `held`).

A poll chooses the due works of a compartment once, then hands them on one after another
under the compartment's handoff lock. Each agent's turn may take many minutes, so a hold
placed after the choosing must be seen again before each agent starts.

Two works of one compartment (recipe with `run`, ROUNDS handoffs at most), one hold that
covers both (the compartment's, the recipe's, or the matter's or process's of a matter's work):
  hold     anybody places the hold. Any time (it takes no handoff lock).
  unhold   a person lifts it. Any time.
  poll     `cpt intake poll` / `cpt work run`: takes the lock, reads the works and the
           holds, chooses what is due and not held, in order.
  hand     hand_one for the next chosen work: reads the work again and [fixed] the holds
           again. Held: not started, nothing recorded. Else the agent's turn starts.
  turn     the turn ends: the handoff row; cpt delivers, or it ended in error (due again
           while rounds are left). The hold is not read here: a turn that started ends.
  person   names a work (`cpt work run <id>`, when no poll has the lock): its turn starts,
           hold or not (the person's choice). Gives verdicts on a delivered work.

Invariants:
  H1 no turn a poll chose starts while the hold is in place
  H2 a work the hold kept from starting is as it was (status, due, handoffs): it stays
     open and due, and no round is used

`old=True`: hand_one does not read the holds (the code before E12).
`rows=True`: hand_one records a handoff row for the work the hold stopped, as it does for
a role the label lost (a mutation: a round is used by a turn that never started).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ROUNDS = 2
WORKS = 2


def model(old=False, rows=False):
    # state: (held, queue (chosen by the poll, not yet handed on), works, turn, bad)
    #   works: per work (status, due, handoffs); turn: the work whose agent runs, or -1
    init = (False, (), (("open", True, 0),) * WORKS, -1, "")

    def actions(s):
        held, queue, works, turn, bad = s
        if bad:
            return []
        out = []

        def to(label, **kw):
            d = dict(held=held, queue=queue, works=works, turn=turn, bad=bad)
            d.update(kw)
            out.append((label, (d["held"], d["queue"], d["works"], d["turn"], d["bad"])))

        def put(k, w):
            return works[:k] + (w,) + works[k + 1:]

        if held:
            to("a person lifts the hold", held=False)
        else:
            to("somebody places the hold", held=True)
        if turn >= 0:
            status, due, handoffs = works[turn]
            to(f"w{turn + 1}: the turn ends: handoff row, cpt delivers", works=put(turn, ("delivered", False, handoffs + 1)), turn=-1)
            to(f"w{turn + 1}: the turn ends in error: handoff row", works=put(turn, ("open", handoffs + 1 < ROUNDS, handoffs + 1)), turn=-1)
        elif queue:
            k, rest = queue[0], queue[1:]
            status, due, handoffs = works[k]
            if status != "open" or handoffs >= ROUNDS:
                to(f"hand_one w{k + 1}: not open, or no rounds left", queue=rest)
            elif held and not old:
                # What hand_one leaves of the work it did not start.
                after = ("open", handoffs + 1 < ROUNDS, handoffs + 1) if rows else works[k]
                why = "" if after == works[k] else "H2: the hold changed a work it kept from starting"
                to(f"hand_one w{k + 1}: held: not started" + (", a handoff row" if rows else ", nothing recorded"), queue=rest, works=put(k, after), bad=why)
            else:
                why = "H1: a turn the poll chose started under the hold" if held else ""
                to(f"hand_one w{k + 1}: the agent's turn starts", queue=rest, turn=k, bad=why)
        else:
            chosen = tuple(k for k, (status, due, _) in enumerate(works) if status == "open" and due)
            if chosen and not held:
                to("poll: reads the works and the holds, chooses what is due", queue=chosen)
            for k, (status, due, handoffs) in enumerate(works):
                if status == "open" and handoffs < ROUNDS:
                    to(f"a person names w{k + 1} (cpt work run <id>): the agent's turn starts", turn=k)
        for k, (status, due, handoffs) in enumerate(works):
            if status == "delivered":
                to(f"the person accepts w{k + 1}", works=put(k, ("accepted", False, handoffs)))
                to(f"the person sends w{k + 1} back", works=put(k, ("open", handoffs < ROUNDS, handoffs)))
        return out

    def invariant(s):
        return s[4] or None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E12 a hold placed while a poll hands its works on")
    ok &= not report("before E12: hand_one does not read the holds (expect: the second work starts under the hold)", check(*model(old=True)))
    ok &= not report("a handoff row for the work the hold stopped (expect H2: a round is used)", check(*model(rows=True)))
    ok &= report("as fixed: H1, H2", check(*model()))
    sys.exit(0 if ok else 1)
