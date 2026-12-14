"""A5: cpt's built-in rule decides only what it is for, and only until the person says
otherwise (src/autonomy/policy.rs `builtin_rules`, src/autonomy/load.rs `load`, src/autonomy/matching.rs
`matches`, src/autonomy/kernel.rs `decide` (src/autonomy/decide.rs `consider` = `gather` + `decide`); src/cli/decide.rs
`knowledge_by`).

Every combination, exhaustively, of:
  the person's policy:  no knowledge rule | a knowledge rule in the shadow | a live one |
                        a live one for another compartment (it does not match this ask);
  a pack:               none | forbids knowledge | keeps everything in the shadow;
  a hold:               none | decision:knowledge;
  what is asked:        `cpt knowledge used` (kind used) | `cpt knowledge adopt-recipe` (adopt);
  who asks:             a program | inside a session.
`load` adds the built-in rule `default-knowledge-used` (live, only kind `used`) after the
person's rules, unless a rule of the person's takes the decision or a pack forbids it;
`fold` lets a pack keep it in the shadow; `consider` takes the first rule that matches, and a
hold sends the decision to the person; a session is refused before any rule
(`person_or_rule`).

Claims:
  C1 the built-in rule decides (live or in the shadow) only kind `used`, asked by a program;
  C2 never when the person wrote a knowledge rule (theirs decides; one for another
     compartment too: the person's rules then govern knowledge), a pack forbids it, or a
     hold is on;
  C3 a pack that keeps everything in the shadow keeps the built-in rule there too.
Known-bad variants: the built-in rule without its `only` (adopting a recipe passes), added
even when the person has a knowledge rule, and added without the packs' forbid.
"""
import itertools
import sys

PERSON = ("none", "shadow", "live", "other")
PACK = ("none", "forbid", "shadow-all")
HOLD = (False, True)
KIND = ("used", "adopt")
WHO = ("program", "session")


def outcome(person, pack, hold, kind, who, only=True, yields=True, packs_forbid=True):
    """(decided by, mode) or ('refused'/'person', None)."""
    if who == "session":
        return ("refused", None)
    rules = []
    if person != "none":
        rules.append(("person", "knowledge", None, "live" if person == "other" else person))
    builtin_in = not (yields and any(r[1] == "knowledge" for r in rules)) and not (packs_forbid and pack == "forbid")
    if builtin_in:
        rules.append(("builtin", "knowledge", "used" if only else None, "live"))
    if pack == "forbid":
        rules = [r for r in rules if r[0] == "builtin"] if not packs_forbid else [r for r in rules if r[1] != "knowledge"]
    if pack == "shadow-all":
        rules = [(n, d, o, "shadow") for n, d, o, _ in rules]
    for name, decision, only_kind, mode in rules:
        if name == "person" and person == "other":
            continue  # its compartment is not this one: `matches` is false
        if decision == "knowledge" and (only_kind is None or only_kind == kind):
            if hold:
                return ("person", None)
            return (name, mode)
    return ("person", None)


def check(**variant):
    for person, pack, hold, kind, who in itertools.product(PERSON, PACK, HOLD, KIND, WHO):
        by, mode = outcome(person, pack, hold, kind, who, **variant)
        case = f"person={person} pack={pack} hold={hold} kind={kind} who={who}"
        if by == "builtin":
            if kind != "used" or who != "program":
                return f"C1: the built-in rule decided {case}"
            if person != "none" or pack == "forbid" or hold:
                return f"C2: the built-in rule decided {case}"
            if pack == "shadow-all" and mode != "shadow":
                return f"C3: the built-in rule decided live under a shadow pack: {case}"
    return None


def report(name, why, expect_bad):
    ok = (why is not None) == expect_bad
    total = len(PERSON) * len(PACK) * len(HOLD) * len(KIND) * len(WHO)
    if why is None:
        print(f"  {'OK  ' if ok else 'FAIL'} {name}: holds in all {total} combinations")
    else:
        print(f"  {'OK  ' if ok else 'FAIL'} {name}: {why}")
    return ok


if __name__ == "__main__":
    print("A5 built-in rules: only what they are for, only until the person says otherwise")
    ok = True
    ok &= report("without `only` (expect a counterexample)", check(only=False), True)
    ok &= report("added even when the person has a knowledge rule (expect a counterexample)", check(yields=False), True)
    ok &= report("added without the packs' forbid (expect a counterexample)", check(packs_forbid=False), True)
    ok &= report("as written", check(), False)
    sys.exit(0 if ok else 1)
