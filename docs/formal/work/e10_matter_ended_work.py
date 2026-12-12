"""E10: the work of a matter that ended waits for nobody (src/matter.rs `abandon`,
`person_move`; crates/cpt-work/src/matter.rs `ended_why`; src/work.rs `load`; src/handoff.rs `run_with` (Pick::Due),
`hand_one`).

A matter ends by being abandoned (a program may: it only narrows) or by reaching a final
state along an edge that does not wait for its work (a person's edge, a fact). Either
writes a matter row and nothing else: the work it opened keeps its rows, so the `due` its
own rows fold to stays as it was. What changes is how the work is read: `work::load` reads
the works and the matters from one index, and a work whose matter ended reads as not due.

One matter, the one work it opened (recipe with `run`, ROUNDS handoffs at most):
  end      a program abandons the matter / a person moves it to a final state. Any time.
  poll     `cpt intake poll` / `cpt work run`: reads the works (one locked read of the
           index: works and matters together), chooses what reads as due.
  hand     hand_one: open and rounds left -> the agent's turn starts (its matter is not
           read again here: a matter that ends now ends "while the agent runs").
  turn     the turn ends: the handoff row; the files are written and cpt delivers, or it
           ended in error (due again by the work's own rows while rounds are left).
  after    cpt reads the work again: a delivered work goes to the recipe's reviewer and
           the rule's verdict, unless its matter ended (then it is left to the person).
  person   names the work (`cpt work run <id>`: the person's choice, also after the end),
           and gives verdicts on a delivered work.

Invariants:
  A1 no turn starts on its own (chosen by a poll) for a work whose matter had ended when
     the poll read it
  A2 no rule gives a verdict on a work whose matter had ended when cpt read it after the turn
  A3 ending the matter changes nothing of the work (status, rows' due, handoffs)

`old=True`: the poll reads the work's rows only (the code before E10).
`rule_checks=False`: after the turn, the matter's end is not looked at (a mutation).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ROUNDS = 2


def model(old=False, rule_checks=True):
    # state: (matter, status, due (as the work's own rows fold), handoffs, pc, bad)
    init = ("active", "open", True, 0, "idle", "")

    def actions(s):
        matter, status, due, handoffs, pc, bad = s
        if bad:
            return []
        out = []

        def to(label, **kw):
            d = dict(matter=matter, status=status, due=due, handoffs=handoffs, pc=pc, bad=bad)
            d.update(kw)
            out.append((label, (d["matter"], d["status"], d["due"], d["handoffs"], d["pc"], d["bad"])))

        ended = matter != "active"
        if not ended:
            for label, end in (("a program abandons the matter", "abandoned"), ("a person moves the matter to a final state", "done")):
                before = len(out)
                to(f"{label} (a matter row only)", matter=end)
                t = out[before][1]
                if t[1:4] != s[1:4]:
                    out[before] = (out[before][0], t[:5] + ("A3: ending the matter changed its work",))
        # What a reader of the works sees as due.
        reads_due = due and status == "open" and (old or not ended)
        if pc == "idle":
            if reads_due:
                why = "A1: a poll chose the work of a matter that had ended" if ended else ""
                to("poll: reads works and matters, the work reads as due: chosen", pc="chosen", bad=why)
            if status == "open" and handoffs < ROUNDS:
                to("a person names the work (cpt work run <id>): the agent's turn starts", pc="turn")
        elif pc == "chosen":
            if status == "open" and handoffs < ROUNDS:
                to("hand_one: open, rounds left: the agent's turn starts", pc="turn")
            else:
                to("hand_one: not open, or no rounds left", pc="idle")
        elif pc == "turn":
            to("the turn ends: handoff row, the files are written, cpt delivers", handoffs=handoffs + 1, due=False, status="delivered", pc="after")
            to("the turn ends in error: handoff row", handoffs=handoffs + 1, due=handoffs + 1 < ROUNDS, pc="idle")
        elif pc == "after":
            if status == "delivered" and (not ended or not rule_checks):
                why = "A2: a rule's verdict on the work of a matter that had ended" if ended else ""
                to("after the turn: the rule accepts (into out/)", status="accepted", pc="idle", bad=why)
                to("after the turn: the rule sends it back", status="open", due=handoffs < ROUNDS, pc="idle", bad=why)
            to("after the turn: left to the person", pc="idle")
        if status == "delivered":
            to("the person accepts", status="accepted")
            to("the person rejects", status="rejected")
            to("the person sends it back", status="open", due=handoffs < ROUNDS)
        return out

    def invariant(s):
        return s[5] or None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E10 the work of a matter that ended waits for nobody")
    ok &= not report("before E10: the poll reads the work's rows only (expect: handed on after the abandon)", check(*model(old=True)))
    ok &= not report("the matter's end not looked at after the turn (expect: a rule's verdict)", check(*model(rule_checks=False)))
    ok &= report("as fixed: A1, A2, A3", check(*model()))
    sys.exit(0 if ok else 1)
