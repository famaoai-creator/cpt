"""A shadow rule an external client saves changes nothing that is decided.

Code: src/proposal/rules.rs save_shadow, leaves_decisions, not_in_shadow_alone;
  src/autonomy/kernel.rs decide (the first rule that takes a request answers for it);
  src/autonomy/load.rs (the rules of autonomy.toml come before those of autonomy.cedar; cpt's own
  rule for a decision stands only where no other rule, live or not, covers it)
Property: for every policy, every proposed rule and every request, who decides (which live rule,
  or the person) is the same before and after the rule is saved without the person; a rule that
  is live, or runs its keys in the shadow, is never saved so; nothing is saved without a live
  save-shadow rule
Result: holds for every policy of up to two TOML rules and one Cedar rule, over two compartments
  and two decisions, cpt's own rule for one of them. Variants that skip the live rule behind it,
  that forget cpt's own rule, that save a live rule, that save
  one that runs its keys, or that do not ask the save-shadow rule each give a counterexample

A rule is (mode, compartment, decision); "*" takes every compartment, a Cedar rule may take every
decision. A person who later writes a live rule behind a shadow one for the same request is told
which rule comes first (kept_in_shadow): that is not modeled here. Nor is a request made from
the policy itself: whether an ended compartment's data goes is asked by live rules alone
(tests/autonomy_cli.rs).
"""
import itertools
import sys

COMPARTMENTS = ("a", "b")
DECISIONS = ("d", "e")
RULES = [(m, c, d) for m in ("live", "shadow") for c in ("*", "a", "b") for d in DECISIONS]
CEDAR = [None] + [(m, c, d) for m in ("live", "shadow") for c in ("*", "a") for d in ("*", "d")]


def takes(rule, c, d):
    return rule[1] in ("*", c) and rule[2] in ("*", d)


BUILTIN = ("live", "*", "e")


def whole(rules):
    """The rules as loaded: cpt's own last, where nothing else covers its decision."""
    return rules if any(r[2] in ("*", BUILTIN[2]) for r in rules) else rules + [BUILTIN]


def decided_by(rules, c, d):
    first = next((r for r in rules if takes(r, c, d)), None)
    return first if first and first[0] == "live" else "person"


def saved(toml, cedar, new, keyed, let, live_behind=True, shadow_only=True, keys=True, ask=True, builtin=True):
    """The policy after a client of compartment `a` proposed `new`, or None: the person looks first."""
    if ask and not let:
        return None
    if shadow_only and new[0] == "live":
        return None
    if keys and keyed:
        return None
    if live_behind and any(r[0] == "live" and r[1] in ("*", new[1]) and r[2] in ("*", new[2]) for r in cedar):
        return None
    after = whole(list(toml) + [new] + cedar)
    if builtin and BUILTIN in whole(list(toml) + cedar) and BUILTIN not in after:
        return None
    return after


def check(**variant):
    n = 0
    for size in range(3):
        for toml in itertools.product(RULES, repeat=size):
            for one in CEDAR:
                cedar = [one] if one else []
                for mode, d, keyed, let in itertools.product(("live", "shadow"), DECISIONS, (False, True), (False, True)):
                    n += 1
                    new = (mode, "a", d)
                    after = saved(toml, cedar, new, keyed, let, **variant)
                    if after is None:
                        continue
                    if not let:
                        return n, "saved though the person let no client save"
                    if keyed:
                        return n, "agents run on a rule nobody looked at"
                    for c, x in itertools.product(COMPARTMENTS, DECISIONS):
                        was, now = decided_by(whole(list(toml) + cedar), c, x), decided_by(after, c, x)
                        if was != now:
                            return n, f"{c}/{x}: decided by {was} before, {now} after saving {new} in {list(toml)} + {cedar}"
    return n, None


def report(name, result, expect_bad):
    n, why = result
    ok = (why is not None) == expect_bad
    print(f"  {'OK  ' if ok else 'FAIL'} {name}: {why or f'holds in all {n} combinations'}")
    return ok


if __name__ == "__main__":
    print("saving a proposed rule in the shadow decides nothing")
    ok = report("as implemented", check(), False)
    ok &= report("broken: a live rule behind it is not looked for (expect a counterexample)", check(live_behind=False), True)
    ok &= report("broken: cpt's own rule is forgotten (expect a counterexample)", check(builtin=False), True)
    ok &= report("broken: a live rule is saved too (expect a counterexample)", check(shadow_only=False), True)
    ok &= report("broken: a rule that runs its keys is saved (expect a counterexample)", check(keys=False), True)
    ok &= report("broken: the person's rule is not asked (expect a counterexample)", check(ask=False), True)
    sys.exit(0 if ok else 1)
