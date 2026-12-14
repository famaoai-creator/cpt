"""A delegated label change cannot widen scouting or release a reserved proposal.

Code: src/label.rs wider, src/scout.rs narrows, apply_reservation, decide;
crates/cpt-work/src/scout.rs reserved_word, person_only
Property: A rule cannot enable a scout, switch its role or destination,
expand its inputs or budget, or release a decision reserved by either label.
Result: All 256 change combinations and four reservation pairs pass. Ignoring
scout changes allows a new scout to start. Checking only the original
reservation allows an automatic take after the person reserves a word.

Each comparison is between two valid labels. Record and word membership are
modelled for one arbitrary item. An unchanged destination and role are required
whenever the scout remains active. The approval of other sections is separate.
"""
from itertools import product


def check_changes(ignore_scout=False):
    for prior, active, same_route, faster, more, new_input, was_reserved, reserved in product((False, True), repeat=8):
        narrows = prior and same_route and not faster and not more and not new_input and (not was_reserved or reserved)
        delegated = ignore_scout or not active or narrows
        # Compare the operations available to each scout. A second run,
        # another proposal and a read of a new record are independent rights.
        old = {"route"} if prior else set()
        if prior and not was_reserved:
            old.add("take")
        new = {"route" if same_route else "other route"}
        new.update(name for flag, name in ((faster, "run"), (more, "propose"), (new_input, "read"), (not reserved, "take")) if flag)
        if delegated and active and not new <= old:
            return False
    return True


def check_pending(original_only=False):
    for original, current in product((False, True), repeat=2):
        person = original or (current and not original_only)
        if not person and (original or current):
            return False
    return True


if __name__ == "__main__":
    assert check_changes() and check_pending()
    assert not check_changes(ignore_scout=True)
    assert not check_pending(original_only=True)
    print("256 changes, four reservation pairs. Both old checks fail.")
