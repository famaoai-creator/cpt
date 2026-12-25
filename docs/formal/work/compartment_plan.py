"""Visibility of kit setup and identity of tracked Work during compartment planning.

Code: src/mcp/external.rs kit_overview, src/kit/overview.rs row,
  projects/workflow/src/bin/cpt-compartment-plan.rs track and route
Property: An external kit row requires tools, egress, accepted extensions and
  an adopted local recipe. A tracked status requires matching scope and a
  unique matching opening. A file check requires an unambiguous live
  agreement in the requested direction with an existing folder.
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


if __name__ == "__main__":
    check(visible, lambda t, e, a, d, local, u: t and e and a and u, 6)
    check(tracked, lambda scope, unique, opening: scope and unique, 3)
    check(file_check, lambda one, direction, active, folder: one and active and folder, 4)
