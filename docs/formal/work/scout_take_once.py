"""A proposal of next work is put into the intake once, and only the person takes theirs.

Code: src/scout.rs `decide`, `run` (the rule's take); src/queue.rs `decide` ("scout"); src/cli/intake.rs `scout_cmd`
Property: T1 at most one item is put for a proposal; T2 a proposal that is the person's (its
scope is rules, or it names a person-only word) is never taken by a rule; T3 a proposal is
taken exactly when its item was put, and a dropped one has none.
Result: holds in all 8 states (a proposal a rule may take) and all 6 (the person's). Without the
book's lock around check, put and mark, the checker finds a person and a rule both putting an
item (T1, after 4 steps; a drop marked over a put, T3, is reachable the same way); with the
person-only check left to the tick alone, a rule's take through `cpt intake scout take` takes the
person's (T2, after 1 step).

The person (at the terminal or in the queue) takes or drops; a live dispatch rule (the tick, or
a program through `cpt intake scout take`) takes. Each decision: check the proposal waits (and,
for a rule, that it is not the person's), put its item (`intake::put`, which never replaces a
file: the item's name comes from its title), mark it taken or dropped. In the code the three are
one step under the book's lock (`with_book`). `old=True` splits them (check, then put, then
mark, each its own step); `tick_only=True` leaves the person-only check to `run`, which puts only
the rule's own proposals to it. Not modelled: `put`'s own refusal of a name already there, which
would turn the second put of T1 into an error rather than a second item (it holds there because
the name is the title's, not because of the lock).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

DECIDERS = ("person", "rule")


def model(person_only, old=False, tick_only=False):
    # state: (proposal state, items put, taken by, pcs per decider, choice per decider)
    init = ("proposed", 0, None, ("idle", "idle"), (None, None))

    def actions(s):
        st, items, by, pcs, words = s
        out = []

        def go(i, pc, *, st=st, items=items, by=by, word=None, label):
            p = list(pcs)
            w = list(words)
            p[i] = pc
            if word is not None:
                w[i] = word
            out.append((label, (st, items, by, tuple(p), tuple(w))))

        for i, who in enumerate(DECIDERS):
            pc = pcs[i]
            choices = ("take", "drop") if who == "person" else ("take",)
            refused = who == "rule" and person_only and not tick_only
            if pc == "idle":
                for w in choices:
                    if not old:
                        # One step under the lock: check, put, mark.
                        if st != "proposed" or refused:
                            go(i, "done", word=w, label=f"{who} {w}: refused (not waiting, or the person's)")
                        elif w == "take":
                            go(i, "done", st="taken", items=items + 1, by=who, word=w, label=f"{who} takes: put, marked")
                        else:
                            go(i, "done", st="dropped", word=w, label=f"{who} drops")
                    elif st == "proposed" and not refused:
                        go(i, "checked", word=w, label=f"{who} {w}: checked, it waits")
                    else:
                        go(i, "done", word=w, label=f"{who} {w}: refused")
            elif pc == "checked":
                if words[i] == "take":
                    go(i, "put", items=items + 1, label=f"{who}: put its item")
                else:
                    go(i, "done", st="dropped", label=f"{who}: marked dropped")
            elif pc == "put":
                go(i, "done", st="taken", by=who, label=f"{who}: marked taken")
        return out

    def invariant(s):
        st, items, by, pcs, _ = s
        if items > 1:
            return f"T1: {items} items put for one proposal"
        if person_only and by == "rule":
            return "T2: a rule took the person's proposal"
        if all(p in ("idle", "done") for p in pcs) and (st == "taken") != (items == 1):
            return f"T3: the proposal is {st} with {items} items put"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("scout: a proposal is put once, and only the person takes theirs")
    for person_only in (False, True):
        ok &= report(f"as fixed, person_only={person_only}: T1, T2, T3", check(*model(person_only)))
    ok &= not report("without the lock (expect: two items, or dropped after put)", check(*model(False, old=True)))
    ok &= not report("person-only check in the tick alone (expect: T2)", check(*model(True, tick_only=True)))
    sys.exit(0 if ok else 1)
