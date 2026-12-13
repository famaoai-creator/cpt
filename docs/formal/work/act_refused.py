"""A write a rule's key refused ends once, as refused, and only on a key's no that has somewhere to go.

Code: src/cli/matters.rs `acts_tick`, src/cli/decide.rs `turn_keys`, src/act.rs `refuse`,
  `deliver`, `withdraw`, src/matter.rs `refusal_goes`
Property: a waiting write ends one way only: it is never both made and refused, nor made twice
  (R1); it is refused only when a key's verdict said no (R3), and only when the matter's process
  names where a refusal goes (R4); the person may deliver or withdraw it meanwhile
Result: holds in every reachable state, with an edge for the refusal and without one (running it
  prints how many). Each of the three known-bad variants gives a counterexample

State: the write's fate (pending, executing, done, withdrawn, refused), how many times it was
made, whether the matter was told it was refused, what the key said, where cpt's tick is, what
the tick saw when it picked the write, and where the person is.

Steps:
  tick:    picks the write while it is pending; turns the key, which says ok, no, or nothing one
           can read; then, under the fates' lock, delivers it (ok) or refuses it (no, and the
           process has an edge whose cause is the refusal); otherwise leaves it to the person.
  person:  at any time, under the same lock, delivers the waiting write or withdraws it (once).
  call:    a delivered write is made, in a step of its own after the lock (the connector).

Known-bad variants: the refusal written from what the tick saw when it picked the write, not
looked at again under the lock (R1: the person delivered it meanwhile); a key that gave no
verdict taken as a refusal (R3); the refusal written whether or not the process names where it
goes (R4: the write would end with no one to take it on).

Limits: one write, one tick and one decision of the person's. Turning the key takes as long as it
takes: the person's steps fall between any two of the tick's. What the key's words say is outside
the model; that the matter moves on the refusal is the edges' (see e2_matter_do).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(edge, locked=True, none_refuses=False, looks_at_edge=True):
    # (fate, made, told_refused, said, tick, saw_pending, person)
    init = ("pending", 0, False, None, "start", False, "idle")

    def actions(s):
        fate, made, told, said, tick, saw, person = s
        out = []

        def go(label, **new):
            v = dict(fate=fate, made=made, told=told, said=said, tick=tick, saw=saw, person=person)
            v.update(new)
            out.append((label, tuple(v.values())))

        def free():
            # What the tick may still end: under the lock it looks again; unlocked, it trusts
            # what it saw when it picked the write.
            return fate == "pending" if locked else saw

        # cpt's tick.
        if tick == "start" and fate == "pending":
            for w in ("ok", "no", "none"):
                go(f"the tick picks it; the key says {w}", said=w, tick="decided", saw=True)
        elif tick == "decided":
            refusal = said == "no" or (said == "none" and none_refuses)
            if said == "ok":
                if free():
                    go("the rule delivers it", fate="executing", tick="calling")
                else:
                    go("the rule finds it decided already", tick="end")
            elif refusal and (edge or not looks_at_edge):
                if free():
                    go("the refusal ends it; the matter is told", fate="refused", told=True, tick="end")
                else:
                    go("the refusal finds it decided already", tick="end")
            else:
                go("it is left to the person", tick="end")
        elif tick == "calling":
            go("the rule's call is made", fate="done", made=made + 1, tick="end")
        # The person.
        if person == "idle" and fate == "pending":
            go("the person delivers it", fate="executing", person="calling")
            go("the person withdraws it", fate="withdrawn", person="done")
        elif person == "calling":
            go("the person's call is made", fate="done", made=made + 1, person="done")
        return out

    def invariant(s):
        fate, made, told, said, tick, saw, person = s
        if made > 1:
            return "R1: the write was made twice"
        if told and made:
            return "R1: the write was both made and refused"
        if told and said != "no":
            return "R3: refused though no key said no"
        if told and not edge:
            return "R4: refused with nowhere to go"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A write a rule's key refused ends once, as refused, and only on a no with somewhere to go")
    for name, edge, variant in [
        ("the refusal not looked at again under the lock", True, dict(locked=False)),
        ("no verdict taken as a refusal", True, dict(none_refuses=True)),
        ("the refusal written with no edge for it", False, dict(looks_at_edge=False)),
    ]:
        ok &= not report(f"{name} (expect a counterexample)", check(*model(edge, **variant)))
    ok &= report("with an edge for the refusal", check(*model(True)))
    ok &= report("without one: the person decides", check(*model(False)))
    sys.exit(0 if ok else 1)
