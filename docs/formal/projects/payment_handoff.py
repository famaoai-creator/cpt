"""A bill is held by one payment at a time, and a payment by one attempt, whichever methods race.

Code: projects/payment/src/ledger.rs `Ledger::load_at`, `Ledger::add`, `Ledger::save`, `Ledger::release`,
  `Payment::run`, `Payment::cancel`
Property: two payments never hold the same bill, one that was refused holds none, and of the
  attempts that race for a payment at most one asks its method, and only after a matching review.
  A bill a payment lets go of has no attempt that may be asking
Result: holds in every interleaving of two plans that share a bill, and of two attempts by
  different methods with a cancellation that frees the bill. Taking the bills one by one leaves a
  refused payment holding one; writing without the version or accepting a future version lets two methods be asked; letting go of
  the bills apart from the version check frees the bill of a payment that is being made.

A plan is one SQL transaction. The bill's identity has no method in it, so the methods
need no rule of their own. Limits: one compartment and one ledger; a payment made
elsewhere is not seen.
"""
from itertools import permutations, product


def plans(atomic):
    """Two plans of bills {1, 2} and {2, 3}, bill by bill or as one step."""
    steps = [(who, bill) for who, bills in (("a", (2, 1)), ("b", (3, 2))) for bill in bills]
    if atomic:
        orders = (((w, b) for w in order for v, b in steps if v == w) for order in permutations("ab"))
    else:
        orders = (o for o in permutations(steps) if all(o.index(x) < o.index(y) for x, y in zip(steps[::2], steps[1::2])))
    for order in orders:
        held, refused = {}, set()
        for who, bill in order:
            if who in refused:
                continue
            if bill in held:
                refused.add(who)
                if atomic:
                    held = {b: w for b, w in held.items() if w != who}
            else:
                held[bill] = who
        if refused & set(held.values()) or len(refused) != 1:
            return False
    return True


def attempts(cas, together=True, check_read=True):
    """Each worker reads, then writes, then asks its own method; the person may cancel."""
    steps = [("site", "read"), ("site", "write"), ("api", "read"), ("api", "write"), ("cancel", "read"), ("cancel", "write")]
    for order in permutations(steps):
        if any(order.index((w, "read")) > order.index((w, "write")) for w in ("site", "api", "cancel")):
            continue
        for reviewed, supplied in product(product((False, True), repeat=2), product((1, 2), repeat=3)):
            expected = dict(zip(("site", "api", "cancel"), supplied))
            ok = dict(zip(("site", "api"), reviewed), cancel=True)
            state, version, seen, asked, freed = "planned", 1, {}, 0, False
            for who, step in order:
                if step == "read":
                    seen[who] = (state, version)
                    continue
                was, at = seen[who]
                if who == "cancel" and was == "planned" and not together:
                    freed = True  # its own write, not one with the version check
                if check_read and at != expected[who]:
                    continue
                if was != "planned" or not ok[who] or (cas and expected[who] != version):
                    continue
                state, version = ("cancelled" if who == "cancel" else "running"), version + 1
                asked += who != "cancel"
                freed = freed or who == "cancel"
            if freed and asked:
                return False
            if asked > 1 or (asked and state == "cancelled") or (asked and not any(reviewed)):
                return False
    return True


if __name__ == "__main__":
    assert plans(True) and not plans(False)
    assert attempts(True) and not attempts(False) and not attempts(True, together=False)
    assert not attempts(True, check_read=False)
    print("payment_handoff: one payment per bill, one attempt per payment; all four mutants rejected")
