"""A16. Host checks for channel choices and surface redaction.
The extension asks for a choice, and the person replies on a channel. Whether a rule
answers it instead is A15.
"""
from itertools import product


def step(case, mutation=None):
    same_tree, open_now, personal, carries, accepted, via, named, owner, valid = case
    visible = same_tree and open_now
    options = visible and (not carries or mutation == "prompt_only")
    eligible = open_now and (same_tree or mutation == "other_tree") and not personal and not carries
    hint = eligible and accepted and via and (named or mutation == "generic")
    receipt = hint and (owner or mutation == "any_user") and valid and mutation != "free_text"
    reminder = visible and not carries if mutation == "old_reminder" else hint
    return options, hint, reminder, receipt


def check():
    variants = ("prompt_only", "other_tree", "generic", "any_user", "free_text", "old_reminder")
    witnesses = {}
    for n, case in enumerate(product((False, True), repeat=9), 1):
        tree, current, person_only, foreign, registered, channel, extension, user, option = case
        show = tree and current and not foreign
        accept = show and not person_only and registered and channel and extension
        expected = show, accept, accept, accept and user and option
        assert step(case) == expected, case
        for variant in variants:
            if variant not in witnesses and step(case, variant) != expected:
                witnesses[variant] = case
    assert len(witnesses) == len(variants)
    print(n, "cases")
    for variant, case in witnesses.items():
        print(variant, case)


if __name__ == "__main__":
    check()
