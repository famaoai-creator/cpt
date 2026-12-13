"""Scout timing cannot change the authority of a label.

Code: src/label.rs for_location, src/scout.rs check_access, schedule, run and decide
Property: Location requires all access checks and is independent of optional
cadence. No scout starts or takes a proposal without a valid schedule.
Result: All 32 combinations pass. Both variants fail for valid access and
invalid cadence, including the former all-or-nothing
admission rule and a missing run-time guard.

The booleans represent validation results on a single typed label. The model
does not abstract away a parse error as an invalid cadence.
"""
from itertools import product


def counterexample(old=False, unchecked=False):
    for typed, role, source, paths, cadence in product((False, True), repeat=5):
        access = typed and role and source and paths
        located = access and (not old or cadence)
        runs = located and (unchecked or cadence)
        if located != access or runs != (access and cadence):
            return (typed, role, source, paths, cadence)
    return None


if __name__ == "__main__":
    assert counterexample() is None
    assert counterexample(old=True) is not None
    assert counterexample(unchecked=True) is not None
    print("32 cases; old and unchecked variants fail on", counterexample(old=True))
