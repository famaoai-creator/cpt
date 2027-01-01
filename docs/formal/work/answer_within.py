"""A call is told as left behind only once it cannot still be running, whatever its connection's time is.

Code: crates/cpt-services/src/act.rs `Fate::left`, `ANSWER_WAIT`, `ANSWER_WITHIN_MAX`; src/act.rs
  `decide_request`, `deliver_impl` (record `answer_within` with the start), `call_via`, `deadline`;
  src/connect.rs (`answer_within` of a command connector)
Property: no write is offered to `cpt act settle` while its call may still be under way (R1: someone
  could say "not made" and it would be made twice); a write whose cpt was stopped in the middle is
  told at the latest once the longest time a connection may declare has passed (R2)
Result: holds in every reachable state (running it prints how many). Each of the two known-bad
  variants gives a counterexample

State: minutes since the start, in fives; whether the call runs, ended or was stopped in the middle;
the time recorded with it; the connection's setting now.

Steps: the clock goes on; the operator changes the setting at any time; the call ends at any time, at
the latest at its deadline (10 minutes for initialize, then the recorded time); cpt is stopped at
any time.

Known-bad variants: the fixed 25 minutes cpt had when every call waited 10 (R1 with a longer time);
the setting as it is now instead of the recorded one (R1 once the operator shortens it).

Limits: one call. What is done with the word is in e2_matter_do. Time passes in steps of five
minutes, so a deadline and the moment after it are told apart only to that.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

INITIALIZE, DEFAULT, ROOM, LONGEST = 2, 2, 1, 24
SETTINGS = (1, DEFAULT, 5, LONGEST)
END = INITIALIZE + LONGEST + ROOM + 1


def model(judge):
    # (time, call, recorded, setting): the call starts with the setting of that moment.
    def over(s):
        _, _, recorded, setting = s
        by = {"recorded": recorded, "fixed": DEFAULT, "setting": setting}[judge]
        return INITIALIZE + by + ROOM

    def left(s):
        return s[1] != "ended" and s[0] > over(s)

    def actions(s):
        if s == "before":
            return [(f"the call starts; its connection says {n * 5} minutes", (0, "running", n, n)) for n in SETTINGS]
        time, call, recorded, setting = s
        out = [(f"the operator sets {n * 5} minutes", (time, call, recorded, n)) for n in SETTINGS if n != setting]
        if call == "running":
            out.append(("the call ends", (time, "ended", recorded, setting)))
            out.append(("cpt is stopped in the middle", (time, "stopped", recorded, setting)))
        # A running call does not outlast its deadline.
        if time < END and (call != "running" or time < INITIALIZE + recorded):
            out.append(("five minutes pass", (time + 1, call, recorded, setting)))
        return out

    def invariant(s):
        if s == "before":
            return None
        if s[1] == "running" and left(s):
            return "R1: told as left behind while its call may still be under way"
        if s[1] == "stopped" and s[0] == END and not left(s):
            return "R2: stopped in the middle, and nobody is told"
        return None

    return "before", actions, invariant


if __name__ == "__main__":
    ok = True
    print("A call is told as left behind only once it cannot still be running")
    for name, judge in [("the fixed 25 minutes", "fixed"), ("the setting as it is now", "setting")]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(judge)))
    ok &= report("the time recorded with the call, as cpt does it", check(*model("recorded")))
    sys.exit(0 if ok else 1)
