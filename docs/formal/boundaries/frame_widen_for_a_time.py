"""What a rule, or the person for some days, gives a label is gone when its time is over.

Code: src/frame/lent.rs `add`, `wrote`, `settle`; src/label.rs `commit`, `take_back`;
  src/proposal/frame.rs `widenings`, `may_by_rule`, `apply_widening`; src/cli/widen.rs
  `lent_tick`, `widen_tick`; src/cli/launch.rs `run_cmd`
Property: W1 nothing given for a time is in the label without the record of it; W2 no session
  starts with it once its time is over; W3 what the person gave for good is not taken back;
  W4 a rule gives nothing that the person took away or whose time was over, nothing a key did
  not say OK to, and nothing while it is held
Result: holds in every state. Nine variants (the time is written after the label; a launch does
  not look; what the person adds again stays for a time; the write does not judge the change
  again; what was over may be given again; a key is asked until it says OK; the keys are not
  asked; the hold is asked only at first; whose a record is is told by who gave it) each have a counterexample

One entry the frame holds. Steps: a program proposes it; the tick asks the rule, its key reads
(a launch of its own, which may take minutes), cpt records the answer (looking at the holds
again) and writes the time and then the label, and may stop between any two; the clock runs out;
the tick, or the start of a session, takes back what is over; the person answers the proposal,
adds the entry (for good, or for some days), removes it, holds and lifts the hold, each between any two of them.

Limits: one proposal at a time, and one entry (each is kept and taken back apart). An entry
removed and added again by hand between two looks of cpt at the label is still for a time. A
session that runs when the time is over keeps the LLM it started with, as when a person narrows.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# who gave it: LENT for a time (a rule, or the person for some days), PERSON for good
NOBODY, LENT, PERSON = None, "for a time", "person"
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
                    to("cpt: writes the label", run="label written", giver=LENT, waiting=False)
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
            to("cpt: writes the label", run=None, giver=LENT, waiting=False, bad=wrong)
            to("cpt: stops between the two", run=None)
        if lent == TIME:
            to("clock: its time is over", lent=OVER)
        if not locked:
            if lent == OVER:
                gone = giver is not NOBODY
                to("tick: takes it back", giver=NOBODY, lent=None, away=away or gone, bad="W3: it was the person's" if giver is PERSON else None)
            # A session starts: what is over goes first, whatever the tick did.
            if giver is LENT and lent == OVER and variant == "launch does not look":
                to("session: starts", bad="W2: with what was over")
            # ---- the person ----
            if waiting:
                to("person: rejects it", waiting=False, away=True)
                if giver is NOBODY:
                    to("person: applies it", waiting=False, giver=PERSON, lent=None, away=False)
            if giver is NOBODY:
                kept = lent if variant == "added again for a time" else None
                if variant == "told by who gave it" and lent:
                    kept = lent  # the person's own write for some days, which never came
                to("person: adds it", giver=PERSON, lent=kept, away=False)
                to("person: adds it for some days", giver=LENT, lent=TIME, away=False)
                to("person: adds it for some days, and cpt stops before the label", lent=TIME)
            else:
                kept = lent if variant == "added again for a time" else None
                to("person: removes it", giver=NOBODY, lent=kept, away=True)
        to("person: lifts the hold" if held else "person: holds the rule", held=not held)
        return out

    return step


def invariant(s):
    giver, lent, run, bad = s[0], s[1], s[3], s[-1]
    if giver is LENT and lent is None and run != "label written":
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
    "told by who gave it",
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
