"""Admission of two competing Work opens for the same resolved artifact.

Code: src/work.rs open_record, src/mcp/external/work_actions.rs work_open
Property: With a common lock around lookup and append, two agents including
  external clients cannot both reserve a free artifact or reuse a pending one.
Result: All actor pairs, starting states and orderings pass. Omitting external
  actors or moving the lookup before the lock admits duplicate reservations.
"""
from itertools import permutations, product


def simulate(actors, initial, schedule, include_external=True):
    occupied = initial in ("open", "delivered")
    allowed = {}
    writes = 0
    for op, i in schedule:
        if op == "lookup":
            checked = actors[i] == "agent" or include_external
            allowed[i] = not (occupied and checked)
        elif allowed[i]:
            occupied = True
            writes += 1
    return writes


def check():
    ops = [(op, i) for i in range(2) for op in ("lookup", "append")]
    omitted = unlocked = False
    for actors in product(("agent", "external"), repeat=2):
        for initial in ("free", "open", "delivered", "accepted", "rejected"):
            expected = int(initial not in ("open", "delivered"))
            for schedule in permutations(ops):
                if any(schedule.index(("lookup", i)) > schedule.index(("append", i)) for i in range(2)):
                    continue
                writes = simulate(actors, initial, schedule)
                if schedule[0][1] == schedule[1][1]:
                    assert writes == expected
                    omitted |= simulate(actors, initial, schedule, False) > expected
                else:
                    unlocked |= writes > expected
    assert omitted and unlocked


if __name__ == "__main__":
    check()
