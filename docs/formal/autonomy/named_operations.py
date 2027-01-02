"""The operations only a rule that names them takes, and that no other rule takes them.

Code: src/autonomy.rs `OPT_IN`; src/autonomy/matching.rs `names_what`, `opt_in`, `names_operation`
Property: N1 an operation of the list is taken only by an entry that is its name, never by a rule
without `what` or by a wildcard; N2 a rule that takes the ordinary operation of a decision does
not take a listed one of it; N3 the list here is the code's (tests/model_gates.rs), so that one
added or dropped in the code is decided here too.
Result: holds for every listed operation and every form of an entry. Without the list, a rule
written before the operation was delegated takes it (N1).

Each line says what the operation would open to a rule written before it. How entries match is
../autonomy/permission_wildcard.py's; what more such a rule needs (keys, a source) is its
loader's, in src/autonomy/load.rs.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from permission_wildcard import matches_operation  # noqa: E402

NAMED = [
    ("new", "personal"),  # a compartment of personal data
    ("label", "widen"),  # more rights for a compartment
    ("label", "frame-narrow"),  # a label changed with nobody asked
    ("label", "frame-widen"),  # more rights with nobody asked, for a time
    ("restore", "replace"),  # files replaced
    ("send", "reconcile"),  # a message said to have gone
    ("act", "made"),  # a write said to be made
    ("act", "not-made"),  # a write made again
    ("rework", "rounds"),  # more rounds than the recipe gives
    ("external", "revoke"),  # a client cut off
    ("external", "install-skill"),
    ("external", "replace-skill"),
    ("external", "remove-skill"),
    ("external", "uninstall"),
    ("external", "save-shadow"),  # rules written into the policy
    ("rule", "frame-add"),  # new rules in effect with nobody asked, for a time
    ("answer", "choice"),  # the operator's choice made for them
    ("answer", "reserved"),  # an answer kept for the operator
    ("dispatch", "scout:reserved"),  # work about rights, rules or checks
]
# A kind of operation, of any number: one for each person's fact (src/matter/facts.rs).
KINDS = [("move", "fact:fix-issue/approved")]
# Decisions whose every operation must be named: the whole of it is such.
WHOLE = [("update", "cpt"), ("publish", "company"), ("filter", "pii")]
ORDINARY = "ordinary"


def takes(listed, entry, op):
    """Whether a rule with `entry` in its `what` (None: no `what`) takes `op`."""
    if entry is None:
        return not listed
    return matches_operation(entry, op, listed)


def rows(unlisted=()):
    """(decision, entry, operation, taken)"""
    out = []
    for decision, op in NAMED + KINDS + WHOLE:
        whole = (decision, op) in WHOLE
        for entry in (None, "*", op[:1] + "*", op[:-1] + "*", op + "*", op, ORDINARY):
            listed = (decision, op) not in unlisted
            out.append((decision, entry, op, takes(listed, entry, op)))
            out.append((decision, entry, ORDINARY, takes(whole, entry, ORDINARY)))
    return out


def broken(table):
    for decision, entry, op, taken in table:
        if op != ORDINARY and taken != (entry == op):
            return decision, entry, op
    return None


if __name__ == "__main__":
    table = rows()
    if sys.argv[1:] == ["--vectors"]:
        print(json.dumps({"named": NAMED, "rows": table}))
        sys.exit(0)
    assert len(set(NAMED)) == len(NAMED)
    assert broken(table) is None, broken(table)
    for one in NAMED + KINDS:
        assert broken(rows([one])), one
    print(f"{len(NAMED)} named operations, {len(table)} cases; each one left out of the list is found")
