"""Recorded person activity on a currently accepted Work.

Code: projects/workflow/src/bin/coverage/lifecycle.rs Inbox and report
Property: Only a matching local put can supply person activity or link
    a Scout decision. A different file with the same bytes cannot.
    Any recorded person activity or retraction excludes a prior acceptance.
Result: 2048 cases pass. Matching only the source and digest mislabels a
    copy, and ignoring a manual put overstates unattended acceptance.
"""
from itertools import product


def observe(case, old):
    local, source, content, prior, path, unique, taken, put_person, opened, acted, retracted = case
    match = local and source and content and prior
    linked = match and path
    scout = match and taken if old else linked and taken and unique
    person = opened or acted or (put_person and (scout if old else linked))
    return scout, not retracted and not person


if __name__ == "__main__":
    copied = missed = False
    for case in product((False, True), repeat=11):
        linked = all(case[:5])
        scout, counted = observe(case, False)
        assert scout == all(case[:7])
        assert counted == (not any(case[8:]) and not (linked and case[7]))
        old_scout, old_counted = observe(case, True)
        copied |= old_scout and not case[4] and not scout
        missed |= old_counted and not counted and not case[6]
    assert copied and missed
