"""A rule the person took away is not added again on the frame's word.

Code: src/frame/rules/taken.rs `Taken::see`, `back`, `accepted`, `writing`, `wrote`;
  src/frame/rules.rs `judge`
Property: T1 where rules inside the frame are added on the verdict, one that cpt saw live and
  the person took away since they accepted the frame is not added, until they give it back or
  accept another frame
Result: holds in every state. Each variant (what was taken away not kept; the policy not held
  against what was seen last; nothing of the text before cpt's own write kept; that kept only
  after the write; the record of another frame used) has a counterexample

Found by this model, and fixed before the code was used: with the text before a write kept only
after it, a rule written by hand, then taken away through cpt, which stops before the record,
was not seen as taken away.

What is added on the verdict is for a time, and one that is over counts as taken away
(rule_frame_for_a_time.py).

State: (the rule is live, the accepted frame, the record: (frame, seen live, taken) or None, a
write of cpt's whose record is not made yet: the rule was live before it or None, the truth:
seen by cpt and taken away since). The text before a write is kept before it: in one step here,
since stopping between the two leaves what is kept true. The frame always holds the rule: what it does not hold is
rule_frame.py's. Accepting a frame whose record cannot be written leaves the record there was. Writes of cpt's are under one lock, so a second one waits; a crash between the
policy and its record loses the record of that write.

Limits: a rule added and taken away by hand with no write of cpt's between is not seen, and is
not counted as taken away here either.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# live, frame, record (frame, seen, taken), pending (the rule was live before), away, known, bad
INIT = (True, None, None, None, False, False, None)


BEFORE = ("the text before not kept", "the text before kept after the write")


def see(record, live, variant):
    frame, seen, taken = record
    if live:
        taken = False
    elif seen and variant != "not kept":
        taken = True
    return frame, live, taken


def actions(variant):
    def step(s):
        live, frame, record, pending, away, known, bad = s
        if bad:
            return []
        out = []

        def wrote(after, who, truth, wrong=None):
            # `known`: cpt saw the rule live (its own write, or the text before one).
            now = record if record is None or variant in BEFORE else see(record, live, variant)
            out.append((who, (after, frame, now, live, truth, known or live, wrong)))

        # The record of cpt's last write is made, or lost in a crash.
        if pending is not None:
            now = record
            if record is not None:
                if variant == "the text before kept after the write":
                    now = see(now, pending, variant)
                now = see(now, live, variant)
            out.append(("cpt: records the write", (live, frame, now, None, away, known, bad)))
            out.append(("cpt: stops before the record", (live, frame, record, None, away, known, bad)))
        else:
            # ---- a program, for the AI ----
            usable = frame is not None and record is not None and (record[0] == frame or variant == "another frame's record")
            if usable and not live:
                at = record if variant == "not held against what was seen" else see(record, live, variant)
                if not at[2]:
                    wrote(True, "program: adds the rule as inside", False, "T1: a rule the person took away came back" if away else None)
            # ---- the person, through cpt ----
            if live:
                wrote(False, "person: takes the rule away", True)
            else:
                wrote(True, "person: writes the rule", False)
            for f in (1, 2):
                if f != frame:
                    kept = see(record, live, variant) if record is not None and record[0] == f else (f, live, False)
                    had = record[1] if record is not None and record[0] == f else live
                    # The record starts after the frame is accepted, or not at all.
                    out.append((f"person: accepts frame {f}", (live, f, kept, None, False, live, bad)))
                    out.append((f"person: accepts frame {f}, and the record fails", (live, f, record, None, False, had, bad)))
        # ---- the person, by hand: no lock, no record ----
        if live:
            out.append(("person: takes it away by hand", (False, frame, record, pending, known, known, bad)))
        elif pending is None:
            out.append(("person: writes it by hand", (True, frame, record, pending, False, False, bad)))
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = ("not kept", "not held against what was seen", *BEFORE, "another frame's record")

if __name__ == "__main__":
    ok = report("rules taken away", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
