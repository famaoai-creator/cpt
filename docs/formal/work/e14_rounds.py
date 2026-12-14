"""E14: what uses up a work's rounds, and what goes on when they ran out
(crates/cpt-work/src/work.rs `fold`: the `handoff`, `deliver`, `verdict` and `rounds` rows;
src/handoff.rs `run_with` (Pick::Due), `hand_one`; src/work.rs `more_rounds`, with its bound in
crates/cpt-work/src/work.rs `more_rounds_refused`).

One work a recipe opened (ROUNDS rounds). The constants are the code's, scaled down.
  poll     `cpt intake poll` / `cpt work run` hands the work on when it is open and due.
  person   names the work (`cpt work run <id>`) while a round is left, due or not.
  turn     how the agent's turn ends, in the handoff row and what follows it:
             delivered   the files are written: cpt delivers. A round.
             nothing     the turn ended, nothing was written. A round; the work is stuck.
             error       the turn ended in an error and nothing was delivered (no answer, a
                         launch that failed). [fixed] No round: due again, FAILED times in a
                         row at most.
             limit       the plan's usage limit refused the turn. No round and no failure:
                         due again (after the wait, which is time and not modelled), LIMITED
                         times in a row at most.
           A turn that ended, a rework and more rounds start both counts again.
  verdict  on a delivered work: accept, or rework (open again; due while a round is left).
  grant    `cpt work rounds`: a person or a named rule gives a work whose rounds ran out
           one more, MORE at most in all. Open: due again.

Invariants:
  R1 a round is used only by a turn that ended (delivered, or wrote nothing): the rounds
     used are the turns that ended
  R2 an agent that always fails stops: the work is not due once FAILED handoffs in a row
     ended in error (or LIMITED were refused), whoever made them, and a poll hands it on at
     most BOUND times in a row with nothing to show
  R3 the rounds used never pass the recipe's and MORE more
  R4 a work is due only while it is open and a round is left

`old=True`: a handoff that ended in error uses a round (the code before E14).
`unbounded=True`: such a handoff uses no round and is not counted either (a mutation).
`gap=True`: after a refusal the work is due by the refusals' count alone (the first draft
of this change: a refusal after the last failure allowed started the work again).
`nocap=True`: `cpt work rounds` gives rounds without the bound (a mutation).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ROUNDS = 2
MORE = 2
FAILED = 3
LIMITED = 2
# The most a poll hands a work on in a row with nothing to show: until one count is full.
BOUND = FAILED + LIMITED - 1


def model(old=False, unbounded=False, gap=False, nocap=False):
    # state: (status, due, used, rounds, failed, limited, ended, row, bad)
    #   used: the rounds used (`handoffs`); rounds: the recipe's and those given
    #   failed: handoffs in a row that ended in error with nothing delivered
    #   limited: turns a usage limit refused; ended: turns that ended (delivered or nothing)
    #   row: handoffs a poll made in a row with nothing to show
    init = ("open", True, 0, ROUNDS, 0, 0, 0, 0, "")

    def actions(s):
        status, due, used, rounds, failed, limited, ended, row, bad = s
        if bad:
            return []
        out = []

        def to(label, **kw):
            d = dict(status=status, due=due, used=used, rounds=rounds, failed=failed, limited=limited, ended=ended, row=row, bad=bad)
            d.update(kw)
            out.append((label, tuple(d[k] for k in ("status", "due", "used", "rounds", "failed", "limited", "ended", "row", "bad"))))

        def turn(who, auto):
            to(f"{who}: the turn delivers", status="delivered", due=False, used=used + 1, failed=0, limited=0, ended=ended + 1, row=0)
            to(f"{who}: the turn ends, nothing written", due=False, used=used + 1, failed=0, limited=0, ended=ended + 1, row=0)
            n = row + 1 if auto else row
            why = "R2: handed on by itself again and again with nothing to show" if n > BOUND else ""
            # Past their bounds the counts change nothing: kept there, so the states are finite.
            f, m = min(failed + 1, FAILED), min(limited + 1, LIMITED)
            if old:
                to(f"{who}: the turn ends in error: a round", due=used + 1 < rounds, used=used + 1, row=n, bad=why)
            elif unbounded:
                to(f"{who}: the turn ends in error: no round, not counted", due=used < rounds, row=n, bad=why)
            else:
                to(f"{who}: the turn ends in error: no round", due=used < rounds and f < FAILED and limited < LIMITED, failed=f, row=n, bad=why)
            if not old:
                again = used < rounds and m < LIMITED and (gap or failed < FAILED)
                to(f"{who}: a usage limit refuses the turn: no round, no failure", due=again, limited=m, row=n, bad=why)

        if status == "open" and used < rounds:
            if due:
                turn("poll", True)
            turn("a person names it", False)
        if status == "delivered":
            to("accept", status="accepted", due=False)
            to("rework", status="open", due=used < rounds, failed=0, limited=0, row=0)
        if status in ("open", "delivered") and used >= rounds:
            given = rounds - ROUNDS
            if given < MORE or nocap:
                why = "R3: more rounds than the bound" if given + 1 > MORE else ""
                to("cpt work rounds: one more", rounds=rounds + 1, failed=0, limited=0, row=0, due=status == "open", bad=why)
        return out

    def invariant(s):
        status, due, used, rounds, failed, limited, ended, row, bad = s
        if bad:
            return bad
        if used != ended:
            return "R1: a round was used by a turn that did not end"
        if used > ROUNDS + MORE:
            return "R3: more rounds used than the recipe's and MORE"
        if due and (status != "open" or used >= rounds):
            return "R4: due with no round left, or not open"
        if due and (failed >= FAILED or limited >= LIMITED):
            return "R2: due again though its failures (or refusals) in a row are used up"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E14 what uses up a work's rounds, and what goes on when they ran out")
    ok &= not report("before E14: a handoff that ended in error uses a round (expect R1)", check(*model(old=True)))
    ok &= not report("no round and no count for such a handoff (expect R2: it never stops)", check(*model(unbounded=True)))
    ok &= not report("a refusal looks at its own count only (expect R2: due again after the last failure)", check(*model(gap=True)))
    ok &= not report("cpt work rounds without its bound (expect R3)", check(*model(nocap=True)))
    ok &= report("as fixed: R1, R2, R3, R4", check(*model()))
    sys.exit(0 if ok else 1)
