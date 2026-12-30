"""Delegation of external MCP cleanup and skills stays narrow and never becomes issuance.

Code: src/main.rs `cpt mcp grant`, `cpt mcp revoke`, `cpt mcp uninstall`,
  `cpt mcp install-skill`, external_by; src/autonomy/load.rs
  (an external rule names
  each operation it takes in `what`); src/autonomy/matching.rs matches;
  src/cli/decide.rs person_or_rule
Property: a program outside sessions may use only a live, valid external rule that matches the
  grant's managed tree and compartment and, when the rule names `to`, the one destination of one named grant;
  a destination-scoped rule never authorizes compartment-wide revocation, nor a skill (which has
  no destination and is for the whole machine, so its rule is too: compartment_matches); shadow rules,
  invalid external rules, sessions and processes carrying an external grant execute nothing;
  a Cedar permit never becomes an external rule, whether it names external or is unconstrained;
  grant issuance and `revoke --all` remain the person's even with a matching wildcard rule
Result: holds in all 2688 combinations of caller, operation, rule shape, compartment scope and
  destination scope. Variants that drop the loader's shape check, the session/external-grant
  boundary, the operation boundary, destination matching, or the live/shadow distinction each
  give a counterexample

This is the outer authority boundary, not the autonomy kernel: hours, holds, breakers, daily
counts, keys and Cedar packs are modeled in the autonomy models. Here a "live" rule means one
that kernel has already allowed to act.

Malformed or missing grant metadata is outside the finite state machine. In the implementation
it is authority-checked as wildcard compartment with no destination, so only a broad rule (or
the person) can clean it up.
"""
import itertools
import sys

CALLERS = ("person", "program", "session", "external-grant-process")
DELEGATED = ("revoke-one", "revoke-compartment", "uninstall", "install-skill")
OPERATIONS = DELEGATED + ("revoke-all", "grant")
RULES = ("none", "live-valid", "shadow-valid", "live-extra-what", "live-no-what", "cedar-explicit", "cedar-broad")


def outcome(
    caller,
    operation,
    rule,
    compartment_matches,
    destination_scoped,
    destination_matches,
    same_tree,
    tree_check=True,
    loader_check=True,
    outer_boundary=True,
    operation_boundary=True,
    destination_check=True,
    live_required=True,
):
    """Who may execute the operation: 'person', 'rule', 'shadow', or 'refused'."""
    if outer_boundary and caller in ("session", "external-grant-process"):
        return "refused"
    if caller == "person":
        return "person"
    if operation in ("revoke-all", "grant") and operation_boundary:
        return "refused"

    # Below is the rule path of a program outside sessions. Invalid external rules never
    # reach matching because the policy does not load them as delegations.
    valid = rule in ("live-valid", "shadow-valid") or (not loader_check and rule in ("live-extra-what", "live-no-what", "cedar-explicit", "cedar-broad"))
    if not valid or rule == "none":
        return "refused"
    if not compartment_matches or (tree_check and not same_tree and operation != "install-skill"):
        return "refused"
    if destination_check and destination_scoped and (operation in ("revoke-compartment", "install-skill") or not destination_matches):
        return "refused"
    if live_required and rule == "shadow-valid":
        return "shadow"
    return "rule"


def check(**variant):
    total = 0
    for caller, operation, rule, compartment_matches, destination_scoped, destination_matches, same_tree in itertools.product(
        CALLERS, OPERATIONS, RULES, (False, True), (False, True), (False, True), (False, True)
    ):
        total += 1
        by = outcome(caller, operation, rule, compartment_matches, destination_scoped, destination_matches, same_tree, **variant)
        case = (
            f"same_tree={same_tree} caller={caller} operation={operation} rule={rule} compartment_matches={compartment_matches} "
            f"destination_scoped={destination_scoped} destination_matches={destination_matches}"
        )
        if by == "rule":
            if caller != "program":
                return total, f"a non-program used a rule: {case}"
            if operation not in DELEGATED:
                return total, f"a rule decided issuance or bulk revocation: {case}"
            if rule != "live-valid":
                return total, f"a rule that was not live and valid decided: {case}"
            if not same_tree and operation != "install-skill":
                return total, f"a rule revoked in another tree: {case}"
            if not compartment_matches:
                return total, f"a rule outside its compartment decided: {case}"
            if destination_scoped and (operation in ("revoke-compartment", "install-skill") or not destination_matches):
                return total, f"a destination-scoped rule decided outside that one destination: {case}"
        if caller in ("session", "external-grant-process") and by in ("person", "rule"):
            return total, f"a session or external-grant process executed: {case}"
        if operation in ("revoke-all", "grant") and caller != "person" and by in ("person", "rule"):
            return total, f"issuance or bulk revocation left the person: {case}"
    return total, None


def report(name, result, expect_bad):
    total, why = result
    bad = why is not None
    ok = bad == expect_bad
    if bad:
        print(f"  {'OK  ' if ok else 'FAIL'} {name}: {why}")
    else:
        print(f"  {'OK  ' if ok else 'FAIL'} {name}: holds in all {total} combinations")
    return ok


if __name__ == "__main__":
    print("external MCP delegation: narrow, live, and never issuance")
    ok = True
    ok &= report("as implemented", check(), False)
    ok &= report("broken: external rules of any shape load (expect a counterexample)", check(loader_check=False), True)
    ok &= report("broken: sessions and external grants may use the rule (expect a counterexample)", check(outer_boundary=False), True)
    ok &= report("broken: issuance and --all consult the rule (expect a counterexample)", check(operation_boundary=False), True)
    ok &= report("broken: managed tree ignored (expect a counterexample)", check(tree_check=False), True)
    ok &= report("broken: destination scope ignored (expect a counterexample)", check(destination_check=False), True)
    ok &= report("broken: a shadow rule executes (expect a counterexample)", check(live_required=False), True)
    sys.exit(0 if ok else 1)
