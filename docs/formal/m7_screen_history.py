"""Compare streaming screenshot replay with the original list over short logs."""
from itertools import product


def reference(rows, target):
    taken, last = [], None
    for slot, kept, fingerprint in rows:
        if 1 <= slot < 3:
            taken.append(slot)
            if kept:
                if fingerprint is None:
                    return "error"
                last = slot, fingerprint
    return target in taken, last


def replay(rows, target, fault=None):
    decided, last = False, None
    for slot, kept, fingerprint in rows:
        if not 1 <= slot < 3:
            continue
        decided |= target == slot
        if kept or fault == "use_skipped":
            if fingerprint is None:
                return "error"
            last = slot, fingerprint
        if decided and fault == "stop_early":
            break
    return decided, last


def main():
    # Two in-range slots and their neighbours. Skipped rows have a fingerprint
    # but never supply the next reference. Kept rows may be malformed.
    alphabet = list(product(range(4), [True], [None, 0, 1])) + list(product(range(4), [False], [0, 1]))
    faults = {"use_skipped", "stop_early"}
    checked = 0
    for length in range(4):
        for rows in product(alphabet, repeat=length):
            for target in (1, 2):
                expected = reference(rows, target)
                assert replay(rows, target) == expected, (rows, target)
                faults = {f for f in faults if replay(rows, target, f) == expected}
                checked += 1
    assert not faults, faults
    print(f"{checked} histories and targets agree, both faulty variants detected")


if __name__ == "__main__":
    main()
