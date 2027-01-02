"""What was turned down of a label's widening is given by no rule, until the person gives it.

Code: src/proposal/refused.rs `of`, `turn`, `key_no`; src/proposal/frame.rs `seen_before`,
  `may_by_rule`; src/proposal.rs `decide_until`; src/cli/widen.rs `widen_one`
Property: N1 a rule gives the entry x only if nobody turned down a proposal that adds it since
  the person last gave it; N2 no key is asked of it then either
Result: holds in every state. Six variants (only a proposal of the same whole label counts, as
  before; the person's no does not count; only the proposals before it are looked at; it is not
  looked at again when the rule writes; the order of the proposals stands for the order of the
  answers; a key's word that comes after the person's answer counts as the later one) each have
  a counterexample

Proposals add x, or x with another entry y. The label has x, and something else (o) that anyone
may change, so that the same proposal makes another label. Steps: a program proposes; the tick
asks the rule's key (which may take minutes, and may die or say nothing) and then writes; the person rejects or
applies what waits; the label changes; x is taken out; each between any two of them.

Limits: at most three proposals. A waiting one is taken as written again when the label changed
(label_written_again.py). That what was taken away is the person's until they set the frame
again is frame_taken_away.py's: here they have always set it since. Names of one host that hold
each other (example.com, api.example.com) count as the same entry.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MOST = 3
WAITS, REJECTED, PERSON, RULE, GONE = "waits", "rejected", "applied by the person", "applied by a rule", "gone"
# a proposal: (adds y too, o of the label it was written against, state, a key was asked and said no
#              or nothing yet, turn of the last word on it)
# state: (x in the label, o, proposals, tick: (phase, i) or None, down: turned down since given, bad)
INIT = (False, 0, (), None, False, None)
NAMES = ("x", "o", "all", "tick", "down", "bad")


def actions(variant):
    def refused(all_, i, o):
        """Whether cpt finds that what proposal `i` adds was turned down."""

        def no(j):
            _, _, state, asked, _ = all_[j]
            if state == REJECTED:
                return variant != "the person's no"
            return state != PERSON and asked and j != i

        if variant == "the same label only":
            return any((all_[j][0], all_[j][1]) == (all_[i][0], o) for j in range(i))
        seen = range(i) if variant == "the ones before only" else range(len(all_))
        if variant == "by number":
            gave = max([j for j in seen if all_[j][2] == PERSON], default=-1)
            return any(no(j) and j >= gave for j in seen)
        gave = max([all_[j][4] for j in seen if all_[j][2] == PERSON], default=-1)
        return any(no(j) and all_[j][4] >= gave for j in seen)

    def step(s):
        now = dict(zip(NAMES, s))
        if now["bad"]:
            return []
        x, o, all_, tick, down = (now[k] for k in NAMES[:5])
        out = []

        def to(name, **c):
            out.append((name, tuple({**now, **c}[k] for k in NAMES)))

        def marked(i, **c):
            keys = ("more", "base", "state", "asked", "turn")
            p = {**dict(zip(keys, all_[i])), **c}
            # A key's word that comes after the person's is no later word on it.
            if all_[i][2] not in (REJECTED, PERSON) or variant == "a key after the person":
                p["turn"] = max(a[4] for a in all_) + 1
            new = [*all_[:i], tuple(p[k] for k in keys), *all_[i + 1 :]]
            # Only the order of the turns says something.
            order = {t: n for n, t in enumerate(sorted({0, *(a[4] for a in new)}))}
            return tuple((*a[:4], order[a[4]]) for a in new)

        if len(all_) < MOST and not x:
            for more in (False, True):
                to("program: proposes it" + (" with another" if more else ""), all=(*all_, (more, o, WAITS, False, 0)))
        for i, (_, _, state, _, _) in enumerate(all_):
            if state != WAITS:
                continue
            if x:
                to("cpt: it is done already", all=(*all_[:i], (*all_[i][:2], GONE, *all_[i][3:]), *all_[i + 1 :]))
                continue
            if tick is None and not refused(all_, i, o) and not all_[i][3]:
                to("tick: asks the key", all=marked(i, asked=True), tick=("reads", i), bad="N2: asked of what was turned down" if down else None)
            to("person: rejects it", all=marked(i, state=REJECTED), down=True)
            to("person: applies it", all=marked(i, state=PERSON), x=True, down=False)
        if tick:
            phase, i = tick
            if phase == "reads":
                to("key: OK", all=marked(i, asked=False), tick=("OK", i))
                # The person answered this one meanwhile: theirs stands.
                to("key: no", all=marked(i), tick=None, down=down or all_[i][2] not in (REJECTED, PERSON))
            else:
                if all_[i][2] == WAITS and not x and (variant == "not looked at again" or not refused(all_, i, o)):
                    to("rule: gives it", all=marked(i, state=RULE), x=True, tick=None, bad="N1: given after it was turned down" if down else None)
                to("rule: does not", tick=None)
            to("tick: dies", tick=None)
        to("label: something else changes", o=1 - o)
        if x:
            to("label: it is taken out", x=False)
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = ("the same label only", "the person's no", "the ones before only", "not looked at again", "by number", "a key after the person")

if __name__ == "__main__":
    ok = report("what was turned down stays so", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        for line in bad[1] if bad and "-v" in sys.argv else []:
            print("        ", line)
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
