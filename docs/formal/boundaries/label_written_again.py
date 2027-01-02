"""A waiting change of a label that is written again makes the same change, and brings no old answer.

Code: src/proposal/label.rs `renew`, `again`, `keys_asked`; src/proposal.rs `insert`, `decide_until`;
  src/proposal/frame.rs `seen_before`; src/cli/widen.rs `widen_tick`, `widen_one`; src/queue.rs `sync_found`
Property: A1 applying it changes the label by the entry it is about and nothing else; A2 what the
  person or a key said of one version decides no other; A3 once the person said no, it is not
  made; A4 a key that did not say OK is not asked again because the label changed
Result: holds in every state. Six variants (a text is applied over a changed label; the proposal
  is written again under its old name; the new one is added and the old one ended in two steps;
  a key's no is not kept with the new one; it is kept only after the key said it; what went
  meanwhile is written back) each have a counterexample

One proposal, which adds entry x. The label has x, and another entry o that the person adds and
takes away meanwhile. A version is the label it was written against, and the text it would write.
Steps: cpt writes the waiting one again when its label changed; the person reads what waits and
answers what they read; the tick asks a key (which may take minutes, and may die), takes its
answer and applies; the person changes the label, each between any two of them.

Limits: one request. At most three versions are written. That a rule gives for a time only, and
asks the holds, is frame_widen_for_a_time.py's.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MOST = 3
# state: (label (x, o), waiting: ids that wait, versions: (base, text) by id, read: what the person
#         read (id, text) or None, tick: (phase, id, text) or None, marked: ids whose key was asked and said no
#         or nothing yet, no: a key said no to the request, rejected, half: an id to end, bad)
INIT = ((0, 1), (0,), (((0, 1), (1, 1)),), None, None, frozenset(), False, False, None, None)
NAMES = ("label", "waiting", "versions", "read", "tick", "marked", "no", "rejected", "half", "bad")


def actions(variant):
    def step(s):
        now = dict(zip(NAMES, s))
        if now["bad"]:
            return []
        label, waiting, versions, read, tick, marked = (now[k] for k in NAMES[:6])
        out = []

        def to(name, **c):
            out.append((name, tuple({**now, **c}[k] for k in NAMES)))

        def applied(name, i, said_of, **c):
            """`i` is written to the label on the word of someone who saw the text `said_of`."""
            base, text = versions[i]
            if i not in waiting or (base != label and variant != "over a changed label"):
                return to(name + ", and is refused", **c)
            wrong = None
            if text != (1, label[1]):
                wrong = "A1: it changes more than what was proposed"
            elif said_of != text:
                wrong = "A2: on a word about another version"
            elif now["rejected"]:
                wrong = "A3: after the person said no"
            to(name, label=text, waiting=(), **{**c, "bad": wrong})

        # ---- cpt: the label changed while it waits ----
        for i in waiting:
            if versions[i][0] == label or (now["half"] is not None):
                continue
            if label[0]:
                to("cpt: it is done already", waiting=tuple(w for w in waiting if w != i))
                continue
            text = (1, versions[i][1][1] if variant == "written back" else label[1])
            if variant == "under its old name":
                to("cpt: writes it again", versions=(*versions[:i], (label, text), *versions[i + 1 :]))
            elif len(versions) < MOST:
                new = len(versions)
                kept = marked | {new} if i in marked and variant != "a no is not kept" else marked
                if variant == "in two steps":
                    to("cpt: adds the new one", versions=(*versions, (label, text)), waiting=(*waiting, new), half=i, marked=kept)
                else:
                    to("cpt: writes it again", versions=(*versions, (label, text)), waiting=(new,), marked=kept)
        if now["half"] is not None:
            to("cpt: ends the old one", waiting=tuple(w for w in waiting if w != now["half"]), half=None)
        # ---- the tick ----
        if tick is None:
            for i in waiting:
                # A new version made of one a key was asked of is the person's.
                first = i == 0 or variant == "under its old name"
                if versions[i][0] == label and (first or i not in marked) and not (first and now["no"]):
                    wrong = "A4: asked again after a no" if now["no"] else None
                    to("tick: asks the key", tick=("reads", i, versions[i][1]), marked=marked if variant == "kept after its word" else marked | {i}, bad=wrong)
        else:
            phase, i, text = tick
            if phase == "reads":
                to("key: OK", tick=("OK", i, text), marked=marked - {i})
                if variant == "kept after its word":
                    to("key: no", tick=("no", i, text), no=True)
                else:
                    to("key: no", tick=None, no=True)
            elif phase == "no":
                to("cpt: keeps the no", tick=None, marked=marked | {i})
            else:
                applied("rule: applies it", i, text, tick=None)
            to("tick: dies", tick=None)
        # ---- the person ----
        for i in waiting:
            if read != (i, versions[i][1]) and versions[i][0] == label:
                to("person: reads it", read=(i, versions[i][1]))
        if read:
            i, text = read
            applied("person: applies it", i, text, read=None)
            if i in waiting:
                to("person: says no", waiting=tuple(w for w in waiting if w != i), rejected=True, read=None)
        to("person: changes another entry", label=(label[0], 1 - label[1]))
        if not label[0]:
            to("person: adds the entry", label=(1, label[1]))
        return out

    return step


def invariant(s):
    return s[-1]


VARIANTS = ("over a changed label", "under its old name", "in two steps", "a no is not kept", "kept after its word", "written back")

if __name__ == "__main__":
    ok = report("a proposed label written again", check(INIT, actions(None), invariant))
    for variant in VARIANTS:
        seen, bad = check(INIT, actions(variant), invariant)
        print(f"  {'OK  ' if bad else 'FAIL'} {variant}: {'counterexample: ' + bad[0] if bad else 'no counterexample'} ({seen} states)")
        for line in bad[1] if bad and "-v" in sys.argv else []:
            print("        ", line)
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)
