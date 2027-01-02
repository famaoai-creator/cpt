"""Rules a rule puts in effect inside the frame: for one time, and never against the person's word.

Code: src/proposal/granted.rs `may`, `given`, `additions`, `put`, `settle_rules`;
  src/frame/rules.rs `for_a_time`; src/autonomy/kernel.rs `decide` (`Rule::over`);
  src/proposal/rules.rs `change_rule`; src/proposal/refused.rs `of_rules`; src/cli/widen.rs
  `rules_tick`
Property: L1 such a rule decides nothing once its time is over, whether the tick ran or not;
  L2 rules hold the same for one time at most without a word of the person's between; L3 nothing
  is put in effect that the person took away or turned down, that a key did not say OK to, or
  that is recorded while it is held; L4 what the person made theirs does not end
Result: holds in every state. Eight variants (the time is asked only by the tick; the same may be
  put in effect while it still decides; what was over may be given again; the write does not
  judge again; the keys are not asked; a key is asked until it says OK; the hold is asked only at
  first; the person's word leaves the time) each have a counterexample

`may` is the whole of what is asked of a proposal before its keys, and again under the lock. With
`--vectors` its table is printed: every row is done with the real files and commands' functions
by tests/model_gates.rs.

One decision the frame holds once. Steps: a program proposes a rule for it; the tick asks the
rule about rules, whose key reads (minutes), cpt records the answer (looking at the holds again)
and writes the rule with its time, and may stop between any two; the clock runs out; the tick
puts the rule back in the shadow; the person answers the proposal, removes the rule, makes it
theirs, holds and lifts the hold, each between any two of them.

Limits: how much the rules add up to is rule_frame.py's, and by-hand changes cpt never saw are
rule_frame_taken.py's. What two rules are both for is told by their fields, and where that is not
plain they are taken to be for the same (`apart`, unit tests). Without the person, a rule for
something else of the same decision is put in effect as its own, each for its time.
"""
import itertools
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

FRAMES = ("none", "not accepted", "holds it", "holds less")
BY = ("program", "agent")
MODES = ("live", "shadow")
# What decides, or did, where the proposed rule would.
THERE = ("nothing", "for a time", "for a time and over", "for a time, for something else", "in the shadow")
# The person's word on the same, or a key's.
SAID = ("nothing", "rejected", "a key said no", "taken away")
RULES = ("live", "shadow", "held")


def may(frame, by, mode, there, said):
    """Whether a live rule about rules is asked of a proposal, and may put it in effect."""
    return frame == "holds it" and by == "program" and mode == "live" and there in ("nothing", "for a time, for something else") and said == "nothing"


def vectors():
    """(frame, by, mode, there, said, the rule about rules, asked, put in effect where it answered)"""
    out = []
    for frame, by, mode, there, said, rule in itertools.product(FRAMES, BY, MODES, THERE, SAID, RULES):
        fits = may(frame, by, mode, there, said)
        out.append((frame, by, mode, there, said, rule, fits and rule == "live", fits))
    return out


TIME, OVER = "for a time", "over"
NAMES = ("rule", "time", "waiting", "run", "held", "away", "refused", "ok", "times", "bad")
# rule: nobody's (None), a rule's, or the person's; times: how often rules gave it since the
# person's last word on it
INIT = (None, None, False, None, False, False, False, False, 0, None)


def actions(variant):
    def step(s):
        now = dict(zip(NAMES, s))
        if now["bad"]:
            return []
        rule, time, waiting, run, held, away, refused, ok, times = s[:-1]
        out = []

        def to(name, **c):
            out.append((name, tuple({**now, **c}[k] for k in NAMES)))

        there = "nothing" if rule is None else "for a time and over" if time == OVER else "for a time"
        if variant == "renewed while it decides" and rule == "a rule's":
            there = "nothing"
        said = "taken away" if away else "a key said no" if refused and variant != "asked until OK" else "nothing"
        fits = waiting and may("holds it", "program", "live", there, said)

        if not waiting and run is None:
            to("program: proposes it", waiting=True, ok=False)
        if run is None and fits and not held:
            to("tick: asks the rule", run="said OK" if variant == "no key" else "key reads")
        if run == "key reads":
            to("key: OK", run="said OK", ok=True)
            to("key: CONCERNS", run=None, refused=True)
        if run == "said OK":
            if not held or variant == "hold asked at first only":
                to("cpt: records the rule's answer", run="recorded", bad="L3: decided while held" if held else None)
            to("cpt: the rule does not take it", run=None)
        if run == "recorded":
            if fits or variant == "not judged again":
                wrong = None
                if away or refused or not ok:
                    wrong = "L3: put in effect against the person's word, or without a key's"
                elif times:
                    wrong = "L2: a second time without the person"
                to("cpt: writes the rule and its time", rule="a rule's", time=TIME, waiting=False, run=None, times=times + 1, bad=wrong)
            to("cpt: stops, or is refused", run=None)
        if time == TIME:
            to("clock: its time is over", time=OVER)
        if time == OVER:
            if variant == "the time asked by the tick":
                to("a request: the rule decides it", bad="L1: after its time")
            to("tick: puts it in the shadow", rule=None, time=None, away=variant != "over given again")
        # ---- the person ----
        theirs = dict(rule="the person's", time=time if variant == "the time stays" else None, away=False, refused=False, times=0)
        if waiting:
            to("person: rejects it", waiting=False, refused=True)
            to("person: applies it", waiting=False, **theirs)
        if rule == "a rule's":
            to("person: makes it theirs (cpt autonomy mode live)", **theirs)
        if rule is not None:
            to("person: removes it", rule=None, time=None, away=True)
        to("person: lifts the hold" if held else "person: holds the rule", held=not held)
        return out

    return step


def invariant(s):
    if s[0] == "the person's" and s[1] is not None:
        return "L4: what the person made theirs still ends"
    return s[-1]


VARIANTS = (
    "the time asked by the tick",
    "renewed while it decides",
    "over given again",
    "not judged again",
    "no key",
    "asked until OK",
    "hold asked at first only",
    "the time stays",
)

if __name__ == "__main__":
    if "--vectors" in sys.argv:
        print(json.dumps(vectors()))
        sys.exit(0)
    ok = report("rules in effect for a time, inside the frame", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        for line in bad[1] if bad and "-v" in sys.argv else []:
            print("        ", line)
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
