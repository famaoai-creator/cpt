"""What the person took away from a label is not given back inside the frame.

Code: src/frame.rs `judge`, `of`; src/frame/taken.rs `see`, `back`, `wrote`, `start`;
  src/label.rs `commit`; src/proposal/frame.rs `apply`
Property: T1 where changes are taken on the verdict, none gives back what the person took away
  since they set the frame; T2 once the person sets the frame again, what it holds can be taken
Result: T1 holds in every state, T2 in one that is reached. Five variants (a label changed by
  hand not looked at; nothing kept when cpt writes; the label written without judging again;
  the record started before the frame is accepted; a missing record read as nothing taken)
  each have a counterexample

Nothing is taken on the verdict today: the steward here is the next step (settings_frame.py).

Label: which of two LLMs it allows. The frame holds one or both. cpt keeps the label it saw last
and what was taken away. Steps: the person adds or takes away through cpt (written and kept
under the lock) or by hand (nothing kept); they set a frame, which accepts its file and then
starts the record again, and may stop in between; the steward reads, then writes, judging
again. The steward's writes are kept too.

Limits: what was both added and taken away by hand between two looks of cpt's is not known to
it: `gone` below counts a removal only of what cpt had seen. An item that is no list (a role,
talk) is kept whole: any widening of it is asked, which is more than the property needs.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LABELS = [frozenset(x) for x in ((), ("a",), ("b",), ("a", "b"))]
NOTHING = frozenset()
FRAMES = (frozenset("a"), frozenset("ab"))

# state: (label, frame, record (seen, taken) or None, setting: the frame accepted and its record
#         not started yet, steward's reading or None, gone: what the person took away, bad)
INIT = (NOTHING, None, None, False, None, NOTHING, None)


def see(record, label):
    seen, taken = record
    return label, taken | (seen - label)


def judge(frame, record, before, after, variant):
    if after <= before:
        return True
    if frame is None or not after <= frame:
        return False
    if record is None:
        return variant == "a missing record as nothing taken"
    if variant != "by hand not looked at":
        record = see(record, before)
    return not (after - before) & record[1]


def actions(variant):
    def step(s):
        label, frame, record, setting, seen, gone, bad = s
        if bad:
            return []
        out = []

        def kept(after):
            if record is None or variant == "nothing kept by cpt's writes":
                return record
            return see(see(record, label) if variant != "by hand not looked at" else record, after)

        known = label if record is None else label & (record[0] | gone)
        for to in LABELS:
            if to != label:
                lost = label - to
                out.append((f"person, through cpt: {sorted(to)}", (to, frame, kept(to), setting, seen, (gone | lost) - to, bad)))
                out.append((f"person, by hand: {sorted(to)}", (to, frame, record, setting, seen, (gone | (lost & known)) - to, bad)))
        # Applying holds the label's lock, and is refused when the label changed since.
        for f in FRAMES:
            if variant == "the record before the frame":
                out.append((f"person: starts the record for {sorted(f)}", (label, frame, (label, NOTHING), setting, seen, gone, bad)))
                out.append((f"person: accepts {sorted(f)}", (label, f, record, setting, seen, NOTHING, bad)))
            else:
                both = (label, f, (label, NOTHING), False, seen, NOTHING, bad)
                out.append((f"person: sets the frame {sorted(f)}", both))
                out.append((f"person: accepts {sorted(f)}, and stops there", (label, f, record, True, seen, gone if record else NOTHING, bad)))
        if seen is None:
            for after in LABELS:
                if after != label and judge(frame, record, label, after, variant):
                    out.append((f"steward: would write {sorted(after)}", (label, frame, record, setting, after, gone, bad)))
        else:
            if variant == "written without judging again" or judge(frame, record, label, seen, variant):
                back = (seen - label) & gone
                wrong = f"T1: {sorted(back)} was given back" if back else None
                out.append((f"steward: writes {sorted(seen)}", (seen, frame, kept(seen), setting, None, gone, wrong)))
            out.append(("steward: drops it", (label, frame, record, setting, None, gone, bad)))
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = (
    "by hand not looked at",
    "nothing kept by cpt's writes",
    "written without judging again",
    "the record before the frame",
    "a missing record as nothing taken",
)

if __name__ == "__main__":
    ok = report("what was taken away", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        for line in bad[1] if bad and "-v" in sys.argv else []:
            print("        ", line)
        ok = ok and bad is not None
    # T2: taken away, the frame set again, and then given.
    given = (NOTHING, FRAMES[1], (NOTHING, NOTHING), False, None, NOTHING, None)
    took = (NOTHING, FRAMES[1], (NOTHING, frozenset("a")), False, None, frozenset("a"), None)
    again = any(t == given for _, t in actions(None)(took))
    ok = ok and again and judge(given[1], given[2], NOTHING, frozenset("a"), None) and not judge(took[1], took[2], NOTHING, frozenset("a"), None)
    sys.exit(0 if ok else 1)
