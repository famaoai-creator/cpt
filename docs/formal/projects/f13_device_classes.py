"""Enumerate the authorization rules for custom input and output classes."""
from itertools import product


def violations(unsafe):
    cases = 0
    counterexamples = []
    for personal_source, person, focus, accepts in product((False, True), repeat=4):
        captures = personal_source and (person or unsafe)
        routes = captures and focus and accepts
        if captures and not (personal_source and person):
            counterexamples.append(("input", "opened without a person"))
        if routes and not (person and personal_source and focus and accepts):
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
