"""A15. Delegation of one queued extension question (src/cli/decide.rs, src/dialog.rs).
A key may see the question before the registration changes. Check disclosure to
the key separately from delivery of the reply. Values A and B are accepted hashes.
"""
from itertools import product


def step(case, omit=None):
    rule, kind, tree, personal, carries, before, after, run, live = case
    checks = dict(named=rule == "exact", text=kind == "text", tree=tree,
                  personal=not personal, local=not carries, accepted=before is not None,
                  live=live)
    asked = all(v for k, v in checks.items() if k != omit)
    checks.update(stable=after == before, tracked=run != "missing", provenance=run != "foreign")
    return asked, asked and all(v for k, v in checks.items() if k != omit)


def check():
    bit = (False, True)
    cases = product(("generic", "other", "exact"), ("text", "confirm", "choose"),
                    bit, bit, bit, (None, "A"), (None, "A", "B"),
                    ("local", "missing", "foreign"), bit)
    mutations = set("named text tree personal local accepted live stable tracked provenance".split())
    witnesses = {}
    delivered = 0
    for count, case in enumerate(cases, 1):
        rule, kind, tree, personal, carries, before, after, run, live = case
        allowed = (rule, kind, tree, personal, carries, before, live) == (
            "exact", "text", True, False, False, "A", True)
        expected = allowed, allowed and (after, run) == ("A", "local")
        assert step(case) == expected, case
        delivered += expected[1]
        for mutation in mutations - witnesses.keys():
            if step(case, mutation) != expected:
                witnesses[mutation] = case
    assert delivered == 1 and witnesses.keys() == mutations
    print(count, "cases,", delivered, "delivery")
    for mutation in sorted(witnesses):
        print("without", mutation, witnesses[mutation])


if __name__ == "__main__":
    check()
