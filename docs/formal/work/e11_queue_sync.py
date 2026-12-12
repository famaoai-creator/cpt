"""E11. Compare src/queue.rs's reference scan to cpt-services queue::Store::sync.
One row is (subject, kind, state, carries, age since answer). Age is measured
relative to the retention boundary. Row order represents question ID order.
"""
from itertools import product


def sync(rows, pending, mode):
    index = {}
    for subject, carries in pending:
        if mode == "last" or subject not in index:
            index[subject] = carries
    out = []
    for subject, kind, state, carries, age in rows:
        if state == "open" and (kind == "decision" or mode == "close_dialog"):
            if mode == "scan":
                match = next((v for s, v in pending if s == subject), None)
            else:
                match = index.get(subject)
            if match is None or (match != carries and mode != "reuse_changed"):
                state, age = "closed", -1
            else:
                carries = match
        if state == "open" or age < 0 or (mode == "keep_expired" and age == 0):
            out.append((subject, kind, state, carries, age))
    opened = {row[0] for row in out if row[2] == "open"}
    for subject, carries in pending:
        if subject not in opened:
            out.append((subject, "decision", "open", carries, -1))
            if mode != "duplicate":
                opened.add(subject)
    return out


def check():
    bits = (False, True)
    events = list(product(("a", "b"), bits))
    variants = ("reuse_changed", "last", "close_dialog", "keep_expired", "duplicate")
    witnesses = {}
    count = 0
    for state, carries, age, size in product(("absent", "open", "answered", "closed"), bits, (-1, 0, 1), range(4)):
        rows = [("dialog", "dialog", "open", False, -1)]
        if state != "absent":
            rows.append(("a", "decision", state, carries, age))
        for pending in product(events, repeat=size):
            count += 1
            reference = sync(rows, pending, "scan")
            actual = sync(rows, pending, "index")
            assert actual == reference, (rows, pending)
            assert sync(actual, pending, "index") == actual
            for mode in variants:
                if mode not in witnesses and sync(rows, pending, mode) != reference:
                    witnesses[mode] = rows, pending
    assert len(witnesses) == len(variants)
    print(count, "cases")
    for mode, case in witnesses.items():
        print(mode, case)


if __name__ == "__main__":
    check()
