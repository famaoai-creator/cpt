"""Visibility of kit setup and identity of tracked Work during compartment planning.

Code: src/mcp/external.rs kit_overview, src/kit/overview.rs row,
  projects/workflow/src/bin/cpt-compartment-plan.rs track, route and project_preview
  projects/workflow/src/bin/compartment/request.rs resolve and execute
Property: Automatic reuse requires a unique classified compatible live scope.
  A changed request or plan never reaches apply.
  An external kit row requires tools, egress, accepted extensions and
  an adopted local recipe. A tracked status requires matching scope and a
  unique matching opening. A file check requires an unambiguous live
  agreement in the requested direction with an existing folder. Completion
  requires a valid linked response in scope with a matching opening, a
  receiving acceptance and verified evidence.
Result: All boolean combinations pass. Omitting local adoption, opening
  identity or direction admits a counterexample in each projection.

The model covers read-only projections on stable snapshots. It does not
model a file transfer, a concurrent edit within one read or an actual grant.
"""
from itertools import product


def check(project, old, size):
    counterexample = False
    for facts in product((False, True), repeat=size):
        assert project(*facts) == all(facts)
        if old(*facts) and not all(facts):
            counterexample = True
    assert counterexample


def visible(tools, egress, accepted, adopted, local, unchanged):
    if not tools or not egress or not accepted:
        return False
    return adopted and local and unchanged


def tracked(scope, unique, opening):
    if not scope:
        return False
    return unique and opening


def file_check(unique, direction, active, folder):
    if not unique or not direction:
        return False
    return active and folder


def complete(scope, opening, linked, valid, accepted, evidence):
    if not scope or not opening or not valid or not linked:
        return False
    return accepted and evidence


def auto_reuse(active, classified, matches, unique, request_pin, plan_pin):
    if not active or not classified or not matches:
        return False
    return unique and request_pin and plan_pin


if __name__ == "__main__":
    check(auto_reuse, lambda active, classified, matches, unique, request, plan:
          active and matches and unique and request and plan, 6)
    check(complete, lambda scope, opening, linked, valid, accepted, evidence:
          scope and opening and linked and accepted and evidence, 6)
    check(visible, lambda t, e, a, d, local, u: t and e and a and u, 6)
    check(tracked, lambda scope, unique, opening: scope and unique, 3)
    check(file_check, lambda one, direction, active, folder: one and active and folder, 4)
