"""A one-off acceptance cannot relax the review condition on later work.

Code: src/remember.rs acceptance_rule, src/autonomy/matching.rs
Property: Every future acceptance derived from a remembered answer requires an OK
  review, even for the always scope. Concerns cannot create a rule.
Result: 64 cases pass. The old advice override accepts 18 cases without OK.
"""
from itertools import product


def derive(original, scope, legacy):
    if original == "concerns":
        return None
    recipe = "draft" if scope == "task" else None
    advice = "any" if legacy and original != "ok" else "ok"
    return recipe, advice


def matches(rule, recipe, verdict):
    if rule is None:
        return False
    required, advice = rule
    return required in (None, recipe) and advice in ("any", verdict)


def cases(legacy):
    verdicts = (None, "none", "ok", "concerns")
    for original, scope, recipe, later in product(verdicts, ("task", "always"), ("draft", "other"), verdicts):
        rule = derive(original, scope, legacy)
        assert (rule is None) == (original == "concerns")
        expected = original != "concerns" and (scope == "always" or recipe == "draft") and later == "ok"
        yield (original, scope, recipe, later), matches(rule, recipe, later), expected


if __name__ == "__main__":
    old = [case for case, actual, expected in cases(True) if actual != expected]
    current = list(cases(False))
    assert old and all(actual == expected for _, actual, expected in current)
    assert any(actual for _, actual, _ in current)
    print(len(current), "cases, legacy counterexamples:", len(old), old[0])
