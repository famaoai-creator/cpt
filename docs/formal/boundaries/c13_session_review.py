"""C13. Exhaustive finite abstractions of destination checks and delayed review."""
from itertools import product


def flow(ignore_owners=False, ignore_provider=False):
    # Bit 0 is the connector, bit 1 its provider. -1 means that an owner vanished.
    checked = 0
    for own, a, b, seen, hosted in product(range(4), range(-1, 4), range(-1, 4), range(4), (False, True)):
        required = 3 if hosted else 1
        labels = [label for i, label in enumerate((a, b)) if seen & (1 << i)]
        allowed = own & required == required
        if not ignore_owners:
            wanted = 1 if ignore_provider else required
            allowed &= all(label >= 0 and label & wanted == wanted for label in labels)
        common = own
        for label in labels:
            common &= max(0, label)
        if allowed != (common & required == required):
            return (own, a, b, seen, hosted)
        checked += 1
    return checked


def review(implicit=False, stale=False):
    # Serialized at the work acceptance lock. Retract returns accepted work to
    # delivered but cannot supply fresh advice. An operator can retry after a hold.
    checked = 0
    for opted, live, held, session, ended, passed, changed, retracted in product((False, True), repeat=8):
        for advice in ("ok", "concerns", None):
            current = None if retracted and not stale else advice
            eligible = not session and not ended and current is not None
            rule = (opted or implicit) and live and not held
            outcome = "delivered"
            if eligible and rule:
                if current == "concerns":
                    outcome = "open"
                elif passed and not changed:
                    outcome = "accepted"
            if outcome != "delivered" and (retracted or not opted or not live or held or session or ended):
                return (opted, live, held, session, ended, retracted, advice)
            if outcome == "accepted" and (not passed or changed or advice != "ok"):
                return (passed, changed, advice)
            checked += 1
    return checked


if __name__ == "__main__":
    assert flow() == 800 and review() == 768
    for case in (flow(ignore_owners=True), flow(ignore_provider=True), review(implicit=True), review(stale=True)):
        assert isinstance(case, tuple)
        print("counterexample", case)
    print("800 destination cases and 768 review cases passed")
