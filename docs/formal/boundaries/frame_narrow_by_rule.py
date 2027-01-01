"""A rule that narrows a label takes only what can be taken back, and never adds up to more.

Code: src/frame.rs `asked`; src/proposal/frame.rs `narrow_by_rule`, `may_by_rule`;
  src/proposal.rs `decide`; src/label.rs `set`, `commit`; src/autonomy/decide.rs `record`
Property: N1 after any changes by a rule the label gives nothing that the label the person left
  did not, and its end is the one they left; N2 a rule writes only a proposal that still waits;
  N3 it does not make a label the person said no to, or changed back since; N4 it decides
  nothing while it is held
Result: holds in every state. Six variants (a role that only reads may be added; an end may be
  given; the write does not look at the label again; nor at whether the proposal still waits; a
  label answered before is asked again; the hold is asked only at first) each have a
  counterexample

Label: how many LLMs (0 or 1), a role (none, limited, or one that only reads but has what the limited
one does not), and whether it ends. A role that only reads counts as narrowing when it is added,
as does an end, as src/label.rs has it. Steps: a program proposes one of four labels (narrower each in
its own way, one of them wider too); for one a rule may
take, cpt asks the rule, records its answer (looking at the holds again), and writes; the person
answers the proposal, writes the label, holds and lifts the hold, each between any two of them.

Limits: one proposal waits at a time. That the frame holds what comes out is settings_frame.py's;
here every label fits it. A hold set between the record and the write does not stop that one
write: N4 is about deciding, as for every rule.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

NONE, LIMITED, READS = range(3)
# (llms, role, ends): the ones a program proposes
LABELS = [(1, NONE, 0), (0, LIMITED, 0), (0, READS, 0), (1, LIMITED, 1)]


def narrows(old, new):
    """src/label.rs `gives(old, new)` is empty."""
    role = new[1] in (NONE, old[1]) or (old[1] == NONE and new[1] == READS)
    return new[0] <= old[0] and role and new[2] >= old[2]


def asked(old, new, variant):
    """src/frame.rs `asked`: what a rule may be asked of."""
    if new == old or not narrows(old, new):
        return False
    if new[2] != old[2] and variant != "an end given":
        return False
    return not (old[1] == NONE and new[1] != NONE) or variant == "a role added"


def within(label, left):
    return label[0] <= left[0] and label[1] in (NONE, left[1]) and label[2] == left[2]


# state: (label, left: what the person left, waiting: (text, base) or None, run: (phase, text,
#         base) or None, held, answered: the labels answered so far, bad)
START = (1, LIMITED, 0)
INIT = (START, START, None, None, False, frozenset(), None)


def actions(variant):
    def step(s):
        label, left, waiting, run, held, answered, bad = s
        if bad:
            return []
        out = []
        if waiting is None and run is None:
            for to in LABELS:
                if to != label:
                    out.append((f"program: proposes {to}", (label, left, (to, label), None, held, answered, bad)))
        if waiting and run is None:
            to, base = waiting
            fresh = to not in answered or variant == "answered before"
            if base == label and asked(label, to, variant) and fresh and not held:
                out.append(("cpt: asks the rule", (label, left, waiting, ("asked", to, base), held, answered, bad)))
        if run:
            phase, to, base = run
            if phase == "asked":
                if not held or variant == "hold asked at first only":
                    wrong = "N4: decided while held" if held else None
                    out.append(("cpt: records the rule's answer", (label, left, waiting, ("recorded", to, base), held, answered, wrong)))
                out.append(("cpt: the rule does not take it", (label, left, waiting, None, held, answered, bad)))
            else:
                waits = waiting == (to, base)
                same = label == base and asked(label, to, variant)
                if (waits or variant == "not whether it waits") and (same or variant == "not the label again"):
                    wrong = None
                    if not waits:
                        wrong = "N2: the person had answered it"
                    elif to in answered:
                        wrong = "N3: the person had answered that label"
                    elif not within(to, left):
                        wrong = f"N1: {to} is not within {left}"
                    out.append((f"cpt: writes {to}", (to, left, None, None, held, answered | {to}, wrong)))
                out.append(("cpt: stops there, or is refused", (label, left, waiting, None, held, answered, bad)))
        # ---- the person, between any two steps (one answer, or change of the label, is a lock's) ----
        if waiting:
            to, base = waiting
            out.append(("person: rejects it", (label, left, None, run, held, answered | {to}, bad)))
            if base == label:
                out.append(("person: applies it", (to, to, None, run, held, answered | {to}, bad)))
        for to in (START, (1, NONE, 0)):
            if to != label:
                out.append((f"person: writes {to}", (to, to, waiting, run, held, answered, bad)))
        out.append(("person: lifts the hold" if held else "person: holds the rule", (label, left, waiting, run, not held, answered, bad)))
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = (
    "a role added",
    "an end given",
    "not the label again",
    "not whether it waits",
    "answered before",
    "hold asked at first only",
)

if __name__ == "__main__":
    ok = report("a rule that narrows", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        for line in bad[1] if bad and "-v" in sys.argv else []:
            print("        ", line)
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
