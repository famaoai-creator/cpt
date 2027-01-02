"""The rules AI adds stay inside the frame the person set for them, however many are added.

Code: src/frame/rules.rs `judge`, `inside`; src/frame.rs `accepted`; src/ext.rs
  `rule_may_accept`
Property: R1 where rules are added on the verdict, no rule is added that leaves what the live
  rules together (also the person's own) may decide a day past the accepted frame; R2 without a frame the person accepted, none is added
Result: holds in every state. Each variant (each rule held alone; a frame counted before it is
  accepted; a frame that is gone counted as the one before it was; the rule written without
  judging again; the person's own rules left out) has a counterexample

Today nothing is taken on the verdict: it marks a proposal, and the person applies it. The
program here takes rules on it, because that is what the frame is for; the model is the ground
for that step, not a description of the code as it runs.

State: (what the live rules decide a day: those AI added, and the person's own; the frame's file, the accepted frame, the rule read, what went wrong). A frame is the most a
day; None: no file. A rule is its `daily` (1 or 2). Fields other than `daily` are compared one
by one by `past`, whose table the unit tests hold: this model is of what adds up, and of when.

Limits: a rule the person took away may come back while the frame holds it. That has to be
asked before rules are added on the verdict (for labels: frame_taken_away.py).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

UNUSABLE = "unusable"
MAX = 4
FRAMES = (None, 2, 3)
# (rules of AI, rules of the person), file, accepted, rule read, bad
INIT = ((0, 0), None, None, None, None)


def judge(rules, frame, daily, variant):
    if frame is None or frame == UNUSABLE:
        return False
    if variant == "each rule alone":
        return daily <= frame
    there = rules[0] if variant == "the person's rules left out" else sum(rules)
    return there + daily <= frame


def actions(variant):
    def step(s):
        rules, file, accepted, seen, bad = s
        if bad:
            return []
        out = []
        frame = file if file == accepted or variant == "counted before accepted" else UNUSABLE
        if file is None and accepted is not None and variant == "a frame that is gone stays":
            frame = accepted
        # ---- a program, for the AI ----
        if seen is None:
            for daily in (1, 2):
                if judge(rules, frame, daily, variant):
                    out.append((f"program: reads {daily} a day as inside", (rules, file, accepted, daily, bad)))
        else:
            if variant == "written without judging again" or judge(rules, frame, seen, variant):
                after = (rules[0] + seen, rules[1])
                wrong = None
                if accepted is None or file != accepted:
                    wrong = "R2: a rule was added without a frame as the person accepted it"
                elif sum(after) > accepted:
                    wrong = "R1: the rules together are past the frame"
                out.append((f"program: adds the rule of {seen}", (after, file, accepted, None, wrong)))
            out.append(("program: drops it", (rules, file, accepted, None, bad)))
        for f in FRAMES:
            if f != file:
                out.append((f"program: writes the frame's file {f}", (rules, f, accepted, seen, bad)))
        # ---- the person ----
        if file != accepted:
            out.append(("person: accepts the file as it is", (rules, file, file, seen, bad)))
        if rules[1] < MAX:
            out.append(("person: writes a rule of 1", ((rules[0], rules[1] + 1), file, accepted, seen, bad)))
        if rules[0]:
            out.append(("person: takes AI's rules away", ((0, rules[1]), file, accepted, seen, bad)))
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = (
    "each rule alone",
    "counted before accepted",
    "a frame that is gone stays",
    "written without judging again",
    "the person's rules left out",
)

if __name__ == "__main__":
    ok = report("the frame of rules", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
