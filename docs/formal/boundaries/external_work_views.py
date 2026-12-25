"""External work views and action admission across a change in holds.

Code: src/mcp/external/briefing.rs work_view, work_origins and next_step, src/mcp/external.rs require_action, src/work.rs evidence_checked and deliver_checked
Property: no work or evidence crosses a refused grant, phase, destination or origin.
  A suggestion is not authorization. Global and compartment holds at dispatch
  block external changes even when a prior resume suggested delivery.
Result: 4096 combinations pass. Checking only current file origins permits blocked evidence. Omitting the origin check, ignoring holds at
  dispatch, or trusting the earlier snapshot yields a counterexample.
"""
from itertools import product


def check():
    cases = 0
    missed_origin = ignored_hold = cached_permission = False
    stale_release = False
    for flags in product((False, True), repeat=12):
        grant, tools, phase, destination, data, evidence, held, reader, review, local, global_hold, new_hash = flags
        base = grant and tools and phase
        disclose = base and destination and data and evidence
        suggest = disclose and not (held or reader or review)
        action = base and not (reader or review)
        admitted = action and disclose and not (local or global_hold)
        record = admitted and new_hash
        if not (destination and data and evidence and new_hash):
            assert not record
            stale_release |= action and destination and data and not (local or global_hold)
        if not all((grant, tools, phase, destination, data, evidence)):
            assert not disclose
            missed_origin |= base and destination
        if held or reader or review:
            assert not suggest
        if local or global_hold:
            assert not admitted
            ignored_hold |= action
            cached_permission |= suggest
        elif suggest:
            assert admitted
        cases += 1
    assert cases == 4096 and stale_release and missed_origin and ignored_hold and cached_permission


if __name__ == "__main__":
    check()
