"""A15. Delegation of one queued extension question (src/cli/decide.rs, src/dialog.rs,
src/queue.rs, src/autonomy/matching.rs).
A key may see the question before the registration changes. Check disclosure to
the key separately from delivery of the reply. Values A and B are accepted hashes.

A question the extension kept for the operator (`person_only`) is a rule's only when its
`what` names reserved questions, and never when its answer decides an issue.

A `confirm` or `choose` question is a rule's only when its `what` names choices, and a rule
naming choices takes no free text. Such a rule in the shadow asks its key too: what the key
chose is kept and compared with the operator's own answer, and delivered to nobody.

`--vectors` gives what the model says of every question before its key is asked, and of the
key's answer to one that is; tests/model_gates.rs asks the code the same.
"""
import json
import sys
from itertools import product

RULES = ("generic", "other", "exact", "exact-choice", "exact-reserved")
WHO = ("operator", "asker", "rule")  # who answers the question in the end


def step(case, omit=None):
    rule, kind, tree, personal, decides, carries, before, after, run, live, option = case
    choice = kind != "text"
    checks = dict(named=rule.startswith("exact"),
                  names_reserved=not personal or rule == "exact-reserved",
                  reserved_only=personal or rule != "exact-reserved",
                  names_choice=personal or not choice or rule in ("exact-choice", "exact-reserved"),
                  choice_only=personal or choice or rule != "exact-choice",
                  tree=tree, undecided=not decides, local=not carries,
                  accepted=before is not None, asks_live=live or choice)
    asked = all(v for k, v in checks.items() if k != omit)
    checks.update(stable=after == before, tracked=run != "missing", provenance=run != "foreign",
                  shown=option or not choice)
    chosen = asked and all(v for k, v in checks.items() if k != omit)
    delivered = chosen and (live or omit == "live")
    # Kept to be compared: what a rule in the shadow chose.
    return asked, delivered, chosen and choice and not live


def agrees(who, same, omit=None):
    """Whether the answer given in the end counts for the rule in the shadow."""
    return same and (who == "operator" or omit == "operators_own")


def check():
    bit = (False, True)
    cases = product(RULES, ("text", "confirm", "choose"),
                    bit, bit, bit, bit, (None, "A"), (None, "A", "B"),
                    ("local", "missing", "foreign"), bit, bit)
    mutations = set("named names_reserved reserved_only names_choice choice_only tree undecided local accepted asks_live live "
                    "stable tracked provenance shown".split())
    witnesses = {}
    delivered = compared = 0
    for count, case in enumerate(cases, 1):
        rule, kind, tree, personal, decides, carries, before, after, run, live, option = case
        text = kind == "text"
        takes = rule == ("exact-reserved" if personal else "exact" if text else "exact-choice")
        allowed = takes and (tree, decides, carries, before) == (True, False, False, "A") and (live or not text)
        good = allowed and (after, run) == ("A", "local") and (text or option)
        expected = allowed, good and live, good and not text and not live
        assert step(case) == expected, case
        delivered += expected[1]
        compared += expected[2]
        for mutation in mutations - witnesses.keys():
            if step(case, mutation) != expected:
                witnesses[mutation] = case
    for who, same in product(WHO, bit):
        assert agrees(who, same) == (who == "operator" and same)
        if agrees(who, same, "operators_own") != agrees(who, same):
            witnesses.setdefault("operators_own", (who, same))
    # Kept for the operator or not: free text, with or without an option in it; a confirm and
    # a choose, an option each.
    assert (delivered, compared) == (8, 4) and witnesses.keys() == mutations | {"operators_own"}
    print(count, "cases,", delivered, "deliveries,", compared, "compared")
    for mutation in sorted(witnesses):
        print("without", mutation, witnesses[mutation])


def vectors():
    """(rule, kind, tree, personal, decides, carries, accepted, live, option, asked, delivered)"""
    bit = (False, True)
    rows = []
    for case in product(RULES, ("text", "confirm", "choose"), bit, bit, bit, bit, bit, bit, bit):
        rule, kind, tree, personal, decides, carries, accepted, live, option = case
        hash_ = "A" if accepted else None
        asked, delivered, _ = step((rule, kind, tree, personal, decides, carries, hash_, hash_, "local", live, option))
        rows.append((*case, asked, delivered))
    return rows


if __name__ == "__main__":
    if sys.argv[1:] == ["--vectors"]:
        print(json.dumps(vectors()))
    else:
        check()
