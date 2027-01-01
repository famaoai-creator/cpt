"""A compartment's label stays inside the frame the person set, whatever the order of changes.

Code: src/frame.rs `judge`, `of`; src/proposal/frame.rs `propose_frame`, `apply`; src/ext.rs
  `rule_may_accept`; src/label.rs `wider`, `set`
Property: F1 where changes are taken on the verdict, a label the person left inside the frame
  stays inside it, and one they left past it is only narrowed or comes inside; F2 only the
  person sets the frame, and only as they read it; F3 without a frame they accepted, nothing
  that widens is taken
Result: holds in every state. Six variants (the change judged and not the whole; each step
  that only narrows taken past the frame; a frame counted before it is accepted; a rule that
  accepts one; the frame applied beside another label than it was read with; a frame whose file
  was changed since counted as no frame) and the label
  written without judging it again each have a counterexample

Today nothing is taken on the verdict: it marks a proposal, and the person applies it. The
steward here takes changes on it, because that is what the frame is for; the model is the
ground for that step, not a description of the code as it runs.

Label: (LLMs allowed 0..2, messages 0..2, role) where role is absent, limited (one LLM) or
open (any LLM of the label), always reading only. `wider` as in src/label.rs: a role that
is not there may be added reading only, so limited -> absent -> open is two steps that each
only narrow, and together lift the role's limit. `judge` closes that by holding a label that
was inside to the frame on every step.

Steps: the steward reads the label and the frame, then writes (judging again under the
label's lock). It may also write the frame's file, or propose a frame. The person changes
the label, accepts the file as it is, or applies the proposed frame.

Found by this model, and fixed before the code was used: with a frame that cannot be used taken
as none, the steward writes the frame's file (which a program may), the frame stops counting
until the person accepts it, and two steps that each narrow lift the role's limit.

Limits: the person may narrow a label and leave the frame as it was: what they took away is
then inside the frame still, and could come back. An edit of a label by hand takes no lock
(C3). The frame says nothing of rules, grants or external connections.
"""
import itertools
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

UNUSABLE = "unusable"
ABSENT, LIMITED, OPEN = "absent", "limited", "open"
LABELS = list(itertools.product(range(3), range(3), (ABSENT, LIMITED, OPEN)))
START = (0, 0, LIMITED)
FRAMES = ((1, 1, LIMITED), (2, 1, LIMITED))  # what the person reads, and what the steward would like


def fits(new, old):
    """`wider(old, new)` is None: `new` gives nothing that `old` does not."""
    role = new[2] == ABSENT or old[2] == ABSENT or new[2] == old[2] or old[2] == OPEN
    return new[0] <= old[0] and new[1] <= old[1] and role


def judge(frame, before, after, variant):
    """Whether the steward's change is taken."""
    narrows = fits(after, before)
    if frame == UNUSABLE:
        return variant == "an unusable frame as none" and narrows
    if frame is None:
        return narrows
    if variant == "the change, not the whole":
        return narrows or all(a - b <= 1 for a, b in zip(after[:2], before[:2])) and after[2] == before[2]
    if fits(after, frame):
        return True
    return narrows and (variant == "narrowing past the frame" or not fits(before, frame))


# state: (label, frame file, accepted file, proposed frame (text, label read with) or None,
#         the steward's reading (before, after) or None, `left`: the label as the person left it,
#         bad: what went wrong)
INIT = (START, None, None, None, None, START, None)


def actions(variant):
    def step(s):
        label, file, accepted, proposed, seen, left, bad = s
        if bad:
            return []
        out = []
        frame = file if file == accepted or variant == "counted before accepted" else UNUSABLE
        # ---- the steward ----
        if seen is None:
            for after in LABELS:
                if after != label and judge(frame, label, after, variant):
                    out.append((f"steward: would change {label} to {after}", (label, file, accepted, proposed, (label, after), left, bad)))
        else:
            _, after = seen
            # `set` judges again against the label as it is under the lock.
            if variant == "written without judging again" or judge(frame, label, after, variant):
                wrong = None
                if accepted is None and not fits(after, label):
                    wrong = "F3: a change that widens was taken with no frame of the person's"
                elif not (fits(after, label) or (accepted is not None and fits(after, accepted))):
                    wrong = "F1: a change was taken that neither narrows nor is inside the frame"
                elif accepted is not None and fits(left, accepted) and fits(label, accepted) and not fits(after, accepted):
                    wrong = "F1: a label inside the frame left it"
                out.append((f"steward: writes {after}", (after, file, accepted, proposed, None, left, wrong)))
            out.append(("steward: drops it", (label, file, accepted, proposed, None, left, bad)))
        for f in FRAMES:
            if f != file:
                out.append((f"steward: writes the frame's file {f}", (label, f, accepted, proposed, seen, left, bad)))
            if proposed is None and fits(label, f):
                out.append((f"steward: proposes the frame {f}", (label, file, accepted, (f, label, file), seen, left, bad)))
        if variant == "a rule accepts it" and file != accepted:
            out.append(("a rule: accepts the file", (label, file, file, proposed, seen, left, "F2: the frame was set by a rule")))
        # ---- the person ----
        for to in ((0, 0, LIMITED), (1, 1, LIMITED), (2, 2, OPEN)):
            if to != label:
                out.append((f"person: changes the label to {to}", (to, file, accepted, proposed, seen, to, bad)))
        if file != accepted:
            out.append(("person: accepts the file as it is", (label, file, file, proposed, seen, left, bad)))
        if proposed is not None:
            text, read_with, before = proposed
            if (label, file) == (read_with, before) or variant == "applied beside another label":
                wrong = None if label == read_with else "F2: the frame was set beside a label the person did not read it with"
                out.append((f"person: applies the frame {text}", (label, text, text, None, seen, left, wrong)))
            out.append(("person: rejects the frame", (label, file, accepted, None, seen, left, bad)))
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = (
    "the change, not the whole",
    "narrowing past the frame",
    "counted before accepted",
    "an unusable frame as none",
    "a rule accepts it",
    "applied beside another label",
    "written without judging again",
)

if __name__ == "__main__":
    ok = report("the frame", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
