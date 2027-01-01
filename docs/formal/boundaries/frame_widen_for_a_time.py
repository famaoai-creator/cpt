"""What a rule gives a label inside the frame is given for a time, and gone when it is over.

Code: src/frame/lent.rs `add`, `wrote`, `settle`; src/label.rs `lend`, `take_back`, `commit`;
  src/proposal/frame.rs `widenings`, `may_by_rule`, `apply_widening`; src/cli/widen.rs
  `lent_tick`, `widen_tick`; src/cli/launch.rs `run_cmd`
Property: W1 nothing a rule gave is in the label without the record of its time; W2 no session
  starts with what a rule gave once its time is over; W3 what the person gave is not taken back;
  W4 a rule gives nothing that the person took away or whose time was over, nothing a key did
  not say OK to, and nothing while it is held
Result: holds in every state. Eight variants (the time is written after the label; a launch does
  not look; what the person adds again stays for a time; the write does not judge the change
  again; what was over may be given again; a key is asked until it says OK; the keys are not
  asked; the hold is asked only at first) each have a counterexample

One entry the frame holds. Steps: a program proposes it; the tick asks the rule, its key reads
(a launch of its own, which may take minutes), cpt records the answer (looking at the holds
again) and writes the time and then the label, and may stop between any two; the clock runs out;
the tick, or the start of a session, takes back what is over; the person answers the proposal,
adds or removes the entry, holds and lifts the hold, each between any two of them.

Limits: one proposal at a time, and one entry (each is kept and taken back apart). An entry
removed and added again by hand between two looks of cpt at the label is still for a time. A
session that runs when the time is over keeps the LLM it started with, as when a person narrows.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

NOBODY, RULE, PERSON = None, "rule", "person"
TIME, OVER = "for a time", "over"

# state: (giver of the entry in the label, lent record, waiting, run, held, away: taken away or
#         over before, refused: a key said no, ok: a key said OK to it, bad)
INIT = (NOBODY, None, False, None, False, False, False, False, None)


def actions(variant):
    def step(s):
        giver, lent, waiting, run, held, away, refused, ok, bad = s
        if bad:
            return []
        out = []

        def to(name, **c):
            now = dict(giver=giver, lent=lent, waiting=waiting, run=run, held=held, away=away, refused=refused, ok=ok, bad=bad)
            now.update(c)
            out.append((name, tuple(now[k] for k in ("giver", "lent", "waiting", "run", "held", "away", "refused", "ok", "bad"))))

        # In the middle of a write cpt holds the label's lock: only the clock, a hold, or its end.
        locked = run in ("time written", "label written")
        fits = giver is NOBODY and (not away or variant == "over given again")
        if not waiting and giver is NOBODY and run is None:
            to("program: proposes it", waiting=True)
        if waiting and run is None and fits and not held and (not refused or variant == "asked until OK"):
            to("tick: asks the rule", run="said OK" if variant == "no key" else "key reads")
        if run == "key reads":
            to("key: OK", run="said OK", ok=True)
            to("key: CONCERNS", run=None, refused=True)
        if run == "said OK":
            if not held or variant == "hold asked at first only":
                to("cpt: records the rule's answer", run="recorded", bad="W4: decided while held" if held else None)
            to("cpt: the rule does not take it", run=None)
        if run == "recorded":
            if (waiting and fits) or variant == "not judged again":
                if variant == "time after the label":
                    to("cpt: writes the label", run="label written", giver=RULE, waiting=False)
                else:
                    to("cpt: writes the time", run="time written", lent=TIME)
            to("cpt: stops, or is refused", run=None)
        if run == "label written":
            to("cpt: writes the time", run=None, lent=TIME)
            to("cpt: stops between the two", run=None)
        if run == "time written":
            wrong = None
            if away:
                wrong = "W4: gives back what was taken away or over"
            elif not ok or refused:
                wrong = "W4: no key said OK, or one said no before"
            to("cpt: writes the label", run=None, giver=RULE, waiting=False, bad=wrong)
            to("cpt: stops between the two", run=None)
        if lent == TIME:
            to("clock: its time is over", lent=OVER)
        if not locked:
            if lent == OVER:
                gone = giver is not NOBODY
                to("tick: takes it back", giver=NOBODY, lent=None, away=away or gone, bad="W3: it was the person's" if giver is PERSON else None)
            # A session starts: what is over goes first, whatever the tick did.
            if giver is RULE and lent == OVER and variant == "launch does not look":
                to("session: starts", bad="W2: with what was over")
            # ---- the person ----
            if waiting:
                to("person: rejects it", waiting=False, away=True)
                if giver is NOBODY:
                    to("person: applies it", waiting=False, giver=PERSON, lent=None, away=False)
            if giver is NOBODY:
                kept = lent if variant == "added again for a time" else None
                to("person: adds it", giver=PERSON, lent=kept, away=False)
            else:
                kept = lent if variant == "added again for a time" else None
                to("person: removes it", giver=NOBODY, lent=kept, away=True)
        to("person: lifts the hold" if held else "person: holds the rule", held=not held)
        return out

    return step


def invariant(s):
    giver, lent, run, bad = s[0], s[1], s[3], s[-1]
    if giver is RULE and lent is None and run != "label written":
        return "W1: in the label, and nothing says until when"
    return bad


VARIANTS = (
    "time after the label",
    "launch does not look",
    "added again for a time",
    "not judged again",
    "over given again",
    "asked until OK",
    "no key",
    "hold asked at first only",
)

if __name__ == "__main__":
    ok = report("a rule that widens for a time", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        for line in bad[1] if bad and "-v" in sys.argv else []:
            print("        ", line)
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
