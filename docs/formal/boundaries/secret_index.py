"""Two secret writers and the index used for cleanup.

Code: src/secrets.rs Store::set, remove_locked, remove_all
Property: every stored value is indexed after each atomic step, including interrupted updates
Result: serialized writers retain both successful writes. Unlocked snapshots lose one, and writing a value first leaves it unlisted.

A backend failure here leaves the old value intact. The model assumes atomic
replacement of each file. It does not model power-loss durability or an external
store committing a write and then reporting an error.
"""
from itertools import combinations, product


def write(state, name, outcome):
    index, values = state
    staged = index | {name}
    yield staged, values
    if outcome == "success":
        yield staged, values | {name}
    elif outcome == "error":
        yield index, values
    # A crash may leave the index ahead of the value.


def remove(state, name):
    index, values = state
    yield index, values - {name}
    yield index - {name}, values - {name}


def run():
    empty = (set(), set())
    for operations in product(("success", "error", "crash", "remove"), repeat=3):
        for names in product("ab", repeat=3):
            state = empty
            expected = set()
            for name, op in zip(names, operations):
                steps = remove(state, name) if op == "remove" else write(state, name, op)
                for state in steps:
                    assert state[1] <= state[0]
                if op == "success":
                    expected.add(name)
                elif op == "remove":
                    expected.discard(name)
                assert state[1] == expected

    lost = False
    for a in combinations(range(4), 2):
        index, snapshots = set(), {}
        for i in range(4):
            writer = "a" if i in a else "b"
            if writer not in snapshots:
                snapshots[writer] = index.copy()
            else:
                index = snapshots[writer] | {writer}
        lost |= len(index) != 2
    assert lost
    old_index, old_values = empty
    assert not (old_values | {"a"}) <= old_index


if __name__ == "__main__":
    run()
