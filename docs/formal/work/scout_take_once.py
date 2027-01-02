"""A proposal of next work is put into the intake once, and a rule takes a reserved one only when it names them.

Code: src/scout.rs `decide`, `run` (the rule's take); src/queue.rs `decide` ("scout"); src/cli/intake.rs `scout_cmd`
Property: T1 at most one item is put for a proposal; T2 a proposal kept for the operator (its
scope is rules, or it names a reserved word) is taken by a rule only when the rule names such
proposals and a key that is not the scout's own role said OK to it; T3 a proposal is taken
exactly when its item was put, and a dropped one has none; T4 a key that did not say OK is not
asked again.
Result: holds for an ordinary proposal and, for a reserved one, for each of the 8 rules (names
them or not, its key independent or the scout's role, the key's word). Without the book's lock
around check, put and mark, the checker finds a person and a rule both putting an item (T1,
after 4 steps; a drop marked over a put, T3, is reachable the same way). T2 is broken by a rule
that names nothing when the check is left to the tick alone, and by the scout's own role as the
key; T4 by a tick that forgets the key's no.

The person (at the terminal or in the queue) takes or drops; a live dispatch rule (the tick,
which comes again, or a program through `cpt intake scout take`) takes. For a reserved proposal
the rule first asks its key, minutes before it decides, and the person may decide meanwhile.
Each decision: check the proposal waits (and what the rule was let take), put its item
(`intake::put`, which never replaces a file: the item's name comes from its title), mark it taken
or dropped. In the code the three are one step under the book's lock (`with_book`). `old=True`
splits them (check, then put, then mark, each its own step); `tick_only=True` leaves the check of
a reserved one to `run`. Not modelled: `put`'s own refusal of a name already there, which would
turn the second put of T1 into an error rather than a second item (it holds there because the
name is the title's, not because of the lock). A label that reserves a word later:
../boundaries/scout_authority.py. Whether the key's role is another agent is not seen here, only
that it is another role.

`--vectors` gives whether a rule may take a reserved proposal in each of the 8 cases;
tests/autonomy_cli.rs runs them with the cpt command and a stand-in key.
"""
import json
import os
import sys
from itertools import product

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

DECIDERS = ("person", "rule")
TICKS = 3


def model(reserved, named=False, independent=True, key_ok=True, old=False, tick_only=False, own_key=False, forgets=False):
    # state: (proposal state, items put, taken by, pcs per decider, choice per decider,
    #         the key's word, times the key was asked, ticks)
    init = ("proposed", 0, None, ("idle", "idle"), (None, None), None, 0, 0)
    turnable = named and (independent or own_key)

    def actions(s):
        st, items, by, pcs, words, key, asked, ticks = s
        out = []

        def go(i, pc, *, st=st, items=items, by=by, word=None, key=key, asked=asked, label):
            p, w = list(pcs), list(words)
            p[i] = pc
            if word is not None:
                w[i] = word
            n = ticks + (i == 1 and pcs[1] == "idle")
            # The tick comes again while the proposal waits.
            if i == 1 and pc == "done" and st == "proposed" and n < TICKS:
                p[1] = "idle"
            out.append((label, (st, items, by, tuple(p), tuple(w), key, asked, n)))

        for i, who in enumerate(DECIDERS):
            pc = pcs[i]
            if who == "rule" and reserved and not tick_only and pc == "idle":
                if st != "proposed" or not turnable or (key == "no" and not forgets):
                    go(i, "done", label="rule: none takes it, or its key said no before")
                else:
                    word = "ok" if key_ok else "no"
                    go(i, "ready" if key_ok else "done", key=word, asked=asked + 1, label=f"rule: its key says {word}")
                continue
            choices = ("take", "drop") if who == "person" else ("take",)
            if pc == "idle" or pc == "ready":
                for w in choices:
                    if not old:
                        # One step under the lock: check, put, mark.
                        if st != "proposed":
                            go(i, "done", word=w, label=f"{who} {w}: refused (not waiting)")
                        elif w == "take":
                            go(i, "done", st="taken", items=items + 1, by=who, word=w, label=f"{who} takes: put, marked")
                        else:
                            go(i, "done", st="dropped", word=w, label=f"{who} drops")
                    elif st == "proposed":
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
        st, items, by, pcs, _, key, asked, _ = s
        if items > 1:
            return f"T1: {items} items put for one proposal"
        if reserved and by == "rule" and not (named and independent and key == "ok"):
            return "T2: a rule took what was kept for the operator"
        if all(p in ("idle", "ready", "done") for p in pcs) and (st == "taken") != (items == 1):
            return f"T3: the proposal is {st} with {items} items put"
        if key == "no" and asked > 1:
            return "T4: a key that refused was asked again"
        return None

    return init, actions, invariant


def rule_takes(m):
    """Whether any run of `m` ends with the rule taking the proposal."""
    seen, todo = {m[0]}, [m[0]]
    while todo:
        for _, t in m[1](todo.pop()):
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return any(s[2] == "rule" for s in seen)


if __name__ == "__main__":
    if sys.argv[1:] == ["--vectors"]:
        print(json.dumps([(*case, rule_takes(model(True, *case))) for case in product((False, True), repeat=3)]))
        sys.exit(0)
    ok = True
    print("scout: a proposal is put once, and a reserved one only by the person or a rule that names it")
    ok &= report("an ordinary proposal: T1, T3", check(*model(False)))
    taken = set()
    for named, independent, key_ok in product((False, True), repeat=3):
        m = model(True, named, independent, key_ok)
        ok &= report(f"reserved, named={named}, independent={independent}, key ok={key_ok}: T1-T4", check(*m))
        # Not vacuous: a rule takes one exactly when all three hold.
        if rule_takes(m):
            taken.add((named, independent, key_ok))
    ok &= taken == {(True, True, True)}
    ok &= not report("without the lock (expect: two items, or dropped after put)", check(*model(False, old=True)))
    ok &= not report("the check in the tick alone (expect: T2)", check(*model(True, tick_only=True)))
    ok &= not report("the scout's own role as the key (expect: T2)", check(*model(True, True, False, own_key=True)))
    ok &= not report("the key's no forgotten (expect: T4)", check(*model(True, True, True, False, forgets=True)))
    sys.exit(0 if ok else 1)
