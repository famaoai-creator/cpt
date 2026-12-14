"""Enumerate the authorization rules for custom input and output classes.

An input that hears or sees other people (a microphone, a camera) is opened by the person, or
by a live capture rule that names its source (src/autonomy/decide.rs consider: `bystanders`), never
by a rule for every source, a Cedar rule, a rule in the shadow or a held one.
"""
from itertools import product


def violations(unsafe):
    cases = 0
    counterexamples = []
    for personal_source, person, focus, accepts, rule_live, rule_names, held in product((False, True), repeat=7):
        by_rule = rule_live and not held and (rule_names or unsafe)
        captures = personal_source and (person or by_rule)
        routes = captures and focus and accepts
        decided = person or (rule_live and rule_names and not held)
        if captures and not (personal_source and decided):
            counterexamples.append(("input", "opened without a person or a live rule that names it"))
        if routes and not (decided and personal_source and focus and accepts):
            counterexamples.append(("input", "routed without the complete intake grant"))
        cases += 1
    for personal_user, lends, takes, role, accepted, current in product((False, True), repeat=6):
        allowed = (personal_user or lends) and takes and role
        delivers = allowed and accepted and (current or unsafe)
        if delivers and not (allowed and accepted and current):
            counterexamples.append(("output", "used a configuration changed after acceptance"))
        cases += 1
    return cases, sorted(set(counterexamples))


if __name__ == "__main__":
    cases, old = violations(unsafe=True)
    assert old
    print(f"Without the new guards: {old}")
    _, current = violations(unsafe=False)
    assert not current
    print(f"Device classes: {cases} configurations, no counterexamples")
