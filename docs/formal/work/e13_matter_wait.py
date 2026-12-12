"""E13. Compare the previous matter-list scan with cpt-work's WriteIndex.

The queried matter is (b, m1) in state review at entry 5. Each snapshot has
up to two writes. Their positions stand for distinct IDs in encounter order.
The display text is outside the model. No transition or delivery is requested.
"""
from itertools import product


def scan(rows, active, held, work):
    pending = []
    unknown = []
    for i, (c, matter, kind, state, entry) in enumerate(rows):
        if c != "b" or matter != "m1":
            continue
        if kind == "pending":
            pending.append(i)
        elif active and state in (None, "review") and entry in (None, 5):
            unknown.append(i)
    reason = ("settle" if unknown else "held" if held else "decision" if pending
              else "none" if not active else "work" if work else "cause")
    return pending, unknown, reason


def indexed(rows, active, held, work, mode="normal"):
    def key(c, matter):
        return (None if mode == "no_compartment" else c,
                None if mode == "no_matter" else matter)

    groups = {}
    for i, (c, matter, kind, state, entry) in enumerate(rows):
        pending, unsettled = groups.setdefault(key(c, matter), ([], []))
        if kind == "pending":
            pending.append(i)
        else:
            unsettled.append((i, state, entry))
    pending, unsettled = groups.get(key("b", "m1"), ([], []))
    unknown = [i for i, state, entry in unsettled
               if (active or mode == "ended") and (state is None or state == "review")
               and (entry is None or entry == 5 or mode == "old_entry")]
    if unknown and not (held and mode == "hold_first"):
        reason = "settle"
    elif held:
        reason = "held"
    elif pending:
        reason = "decision"
    elif active:
        reason = "work" if work else "cause"
    else:
        reason = "none"
    return pending, unknown, reason


def check():
    variants = {"no_compartment", "no_matter", "old_entry", "ended", "hold_first"}
    writes = []
    for c, matter in [("b", "m1"), ("a", "m1"), ("b", "m2")]:
        writes.append((c, matter, "pending", None, None))
        writes.extend((c, matter, "unknown", s, e)
                      for s, e in product((None, "review", "other"), (None, 5, 1)))
    count = 0
    for size in range(3):
        for rows in product(writes, repeat=size):
            for flags in product((False, True), repeat=3):
                expected = scan(rows, *flags)
                assert indexed(rows, *flags) == expected, (rows, flags)
                count += 1
                for mode in sorted(variants):
                    if indexed(rows, *flags, mode) != expected:
                        print(mode, rows, flags)
                        variants.remove(mode)
    assert not variants, variants
    print(count, "cases")


if __name__ == "__main__":
    check()
