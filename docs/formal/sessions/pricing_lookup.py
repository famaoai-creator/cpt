"""Fallback model lookup after exact ids and aliases have missed.

Code: crates/cpt-adapter/src/pricing.rs find
Property: The single pass selects the same registry key as stable descending
    length order, including ties between models and aliases. Resolution of
    the selected key happens afterwards, even for a dangling alias.
Result: All 9,331 sequences of up to five candidates pass. Replacing a match
    on equal length picks the second of two matching keys of length one.
"""
from itertools import product


def select(entries, replace_equal=False):
    best = None
    for i, (size, matches) in enumerate(entries):
        if best is not None:
            previous = entries[best][0]
            if previous > size or (previous == size and not replace_equal):
                continue
        if matches:
            best = i
    return best


if __name__ == "__main__":
    candidates = list(product((1, 2, 3), (True, False)))
    for count in range(6):
        for entries in product(candidates, repeat=count):
            ordered = sorted(range(count), key=lambda i: -entries[i][0])
            expected = next((i for i in ordered if entries[i][1]), None)
            assert select(entries) == expected
    tie = [(1, True), (1, True)]
    assert select(tie) == 0 and select(tie, replace_equal=True) == 1
