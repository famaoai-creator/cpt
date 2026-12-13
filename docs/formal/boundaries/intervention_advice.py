"""A selected role is still checked when the child is started.

Code: src/label.rs launch_role_name, src/run.rs plan, src/hook.rs evaluate,
    projects/workflow/src/bin/coverage/advice.rs checked
Property: A request checked against a safe initial label cannot proceed
    under another compartment or a widened role. A proposal must refer to
    an observation and have a clean run record.
Result: 2048 launch/evidence and 4 post-launch combinations pass. Checking only at agent selection permits
    a change of role before launch. Trusting any syntactically valid answer
    permits proposals for absent signals and answers with foreign origins.
"""
from itertools import product


def accept(launch, evidence, old):
    # Selection saw a restricted role. Each input describes the later plan.
    if old:
        return True
    if not all(launch):
        return False
    observed, writes, denied, foreign_read, foreign_source = evidence
    return observed and not (writes or denied or foreign_read or foreign_source)


if __name__ == "__main__":
    widened = unsupported = contaminated = False
    for flags in product((False, True), repeat=11):
        # Same compartment, no writes, shell, connections, devices, subagents.
        launch, evidence = flags[:6], flags[6:]
        expected = all(flags[:7]) and not any(flags[7:])
        assert accept(launch, evidence, False) == expected
        if accept(launch, evidence, True) and not expected:
            widened |= not all(launch) and evidence[0] and not any(evidence[1:])
            unsupported |= all(launch) and not any(evidence)
            contaminated |= all(launch) and evidence[0] and evidence[-1]
    assert widened and unsupported and contaminated

    # The old hook used only the role in the current label.
    counterexample = False
    for widened, file_read in product((False, True), repeat=2):
        current_role_allows = file_read or widened
        allowed = current_role_allows and file_read
        assert allowed == file_read
        counterexample |= current_role_allows and not file_read
    assert counterexample
