"""A person's fact that a rule lets a program record ends a matter and does nothing else.

Code: src/matter/facts.rs `to_delegate`, `ends`; src/matter.rs `give_fact`; src/cli/decide.rs `fact_by`; crates/cpt-work/src/matter.rs `takes`; src/autonomy/matching.rs `names_fact`
Property: F1 a fact a rule let a program record never moves a matter to a state that is not
final; F2 it is recorded only while it ends the matter from the state it is in and nothing holds
the matter; F3 only a live rule that names the fact lets it be recorded (`fact:<process>/<fact>`).
Result: holds in all reachable states, and for every row of `--vectors`. Without the second check
under the matter lock, a matter moved or held after the rule was asked gets the fact (F2, 3
steps). Without that check and the one where the edge is passed, the fact moves the matter on
(F1, 4 steps). The check where the edge is passed keeps F1 alone.

The program asks the rule first and records afterwards, under the matter lock; a person may move
the matter, hold it, or lift the hold in between, and the tick passes edges. In state `wait` the
fact ends the matter; in `other`, where a person may move it, the same fact leads on to `next`.

Not modelled: whether what the program says is so. Nobody checks it, as for a fact of
`from = "any"`; that is why it may only end a matter. A rule revoked between its decision and the
record: the decision stands, as for every rule.

`--vectors` gives, for each origin of a fact, who gives it, its value and a hold, whether it is
recorded and where the matter is after the tick; tests/matter.rs does them with the cpt command.
"""
import json
import os
import sys
from itertools import product

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

LEADS = {"wait": "done", "other": "next"}  # where the fact leads, by state


def model(recheck=True, guard=True):
    # (the matter's state, held, the program: idle/asked/gave, the state the fact was recorded
    #  in, whether it was recorded where it ends and nothing holds, what the fact moved it to)
    init = ("wait", False, "idle", None, True, None)

    def ends(at, held):
        return not held and LEADS.get(at) == "done"

    def actions(s):
        at, held, pc, given, right, moved = s
        out = []
        if pc == "idle" and ends(at, held):
            out.append(("the rule lets the program record it", (at, held, "asked", given, right, moved)))
        if pc == "asked" and at != "done" and (not recheck or ends(at, held)):
            out.append((f"the program records it in {at}", (at, held, "gave", at, ends(at, held), moved)))
        if at == "wait" and not held:
            out.append(("a person moves the matter to other", ("other", held, pc, given, right, moved)))
        if at == "other" and not held:
            out.append(("a person moves the matter to wait", ("wait", held, pc, given, right, moved)))
        out.append(("held" if not held else "lifted", (at, not held, pc, given, right, moved)))
        # A fact counts only in the stay it was recorded in; coming back is another stay.
        if given == at and not held and moved is None and (not guard or LEADS[at] == "done"):
            out.append((f"the tick passes the edge to {LEADS[at]}", (LEADS[at], held, pc, given, right, LEADS[at])))
        return out

    def invariant(s):
        if s[5] not in (None, "done"):
            return f"F1: the fact moved the matter on to {s[5]}"
        if not s[4]:
            return f"F2: recorded in {s[3]}, where it does not end the matter, or while held"
        return None

    return init, actions, invariant


WHO = ("person", "none", "any-move", "star", "other-fact", "other-process", "shadow", "named")


def vectors():
    """(from, who, value, held, recorded, state after)"""
    rows = []
    for origin, who, value, held in product(("person", "any", "source:gh"), WHO, ("end", "on", "else"), (False, True)):
        # A declaration lets a fact of `any` end a matter only: it has no edge for "on".
        to = {"end": "done", "on": "next" if origin == "person" else None}.get(value)
        if origin == "person":
            recorded = who == "person" or (who == "named" and to == "done" and not held)
        else:
            recorded = origin == "any"
        rows.append((origin, who, value, held, recorded, to if recorded and to and not held else "wait"))
    return rows


if __name__ == "__main__":
    if sys.argv[1:] == ["--vectors"]:
        print(json.dumps(vectors()))
        sys.exit(0)
    ok = report("a delegated fact", check(*model()))
    f1_alone = model(recheck=False)
    only_f1 = check(f1_alone[0], f1_alone[1], lambda s: (w := f1_alone[2](s)) and w.startswith("F1") and w or None)
    ok &= report("without the check under the lock, F1 alone", only_f1)
    print("  The mutations below must FAIL:")
    for name, args in [("no check under the lock", dict(recheck=False)), ("no check where the edge is passed either", dict(recheck=False, guard=False))]:
        init, actions, invariant = model(**args)
        want = "F2" if args.get("guard", True) else "F1"
        seen = check(init, actions, lambda s: (w := invariant(s)) and w.startswith(want) and w or None)
        report(name, seen)
        ok &= seen[1] is not None
    sys.exit(0 if ok else 1)
