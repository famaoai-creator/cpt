"""`cpt do` (src/start.rs): one yes to a plan does that plan, and accepts nothing else.

Code: src/start.rs `plan`, `carry_out`, `accept_kit`; src/ext.rs `accept_file`;
  src/label.rs `edit` (its `was`)
Property: what is accepted is the content shown; an unrelated pending file is never
  accepted; the label written is the one shown; nothing is written without a yes
Result: holds in all 137 reachable states. Without comparing the plan, accepting a file as
  it is found, accepting every pending file, or merging into whatever label is there gives a
  counterexample (4 to 6 steps)

The person is shown a plan made from the shelf's kit file and the compartment's label, and
says yes to it. Before and between the steps of doing it, another process may change the kit
on the shelf, the label, or what was placed under the operator's files; and one unrelated
operator's file waits for the person's own accept all along.

As implemented: the plan is made again and must be the shown one (its sha256); the kit file is
placed from the shelf as it is then; it is accepted only by the content the plan has
(`accept_kit`, `accept_file` of that sha256); the label is merged only into the text the plan
read (`was`, under the label's lock).

Known-bad variants: the plan not compared; the file accepted as it is found; every pending
file accepted; the label merged into whatever is there.

Not claimed: that a skill (common's, not an operator's file) stays as it was between the
second plan and its copy: the model has the operator's files and the label only.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(compare=True, by_content=True, only_own=True, was=True):
    # (pc, shelf, label, shown, plan, placed, accepted, other_accepted, merged_into, changes)
    #   shelf, label, placed: content versions; shown, plan: (shelf, label) or None
    init = ("ask", 0, 0, None, None, None, None, False, None, 2)

    def actions(s):
        pc, shelf, label, shown, plan, placed, acc, other, merged, left = s
        out = []
        if left:
            n = left - 1
            out.append(("someone changes the shelf", (pc, shelf + 1, label, shown, plan, placed, acc, other, merged, n)))
            if merged is None:
                out.append(("someone changes the label", (pc, shelf, label + 1, shown, plan, placed, acc, other, merged, n)))
            if placed is not None and acc is None:
                out.append(("someone changes what was placed", (pc, shelf, label, shown, plan, 100 + left, acc, other, merged, n)))
        if pc == "ask":
            out.append(("the plan is shown", ("shown", shelf, label, (shelf, label), plan, placed, acc, other, merged, left)))
        elif pc == "shown":
            out.append(("the person says no", ("end",) + s[1:]))
            now = (shelf, label)
            out.append(("yes; planned again", ("place" if not compare or now == shown else "end", shelf, label, shown, now, placed, acc, other, merged, left)))
        elif pc == "place":
            out.append(("the kit is placed", ("accept", shelf, label, shown, plan, shelf, acc, other, merged, left)))
        elif pc == "accept":
            if by_content and placed != plan[0]:
                out.append(("not what was shown: refused", ("end",) + s[1:]))
            else:
                out.append(("accepted", ("label", shelf, label, shown, plan, placed, placed, other or not only_own, merged, left)))
        elif pc == "label":
            if was and label != plan[1]:
                out.append(("the label changed: refused", ("end",) + s[1:]))
            else:
                out.append(("the label is merged", ("end", shelf, label, shown, plan, placed, acc, other, label, left)))
        return out

    def invariant(s):
        _, _, _, shown, _, _, acc, other, merged, _ = s
        if other:
            return "an unrelated pending file was accepted"
        if acc is not None and (shown is None or acc != shown[0]):
            return "a file the person was not shown was accepted"
        if merged is not None and (shown is None or merged != shown[1]):
            return "the label written is not the one shown"
        return None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = True
    ok &= report("cpt do as implemented", model())
    ok &= not report("broken: the plan not compared", model(compare=False))
    ok &= not report("broken: accepted as it is found", model(by_content=False))
    ok &= not report("broken: every pending file accepted", model(only_own=False))
    ok &= not report("broken: merged into whatever is there", model(was=False))
    sys.exit(0 if ok else 1)
