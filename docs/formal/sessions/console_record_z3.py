"""Eligibility of a stored grant before Console authenticates the caller.

Code: src/console.rs load, list, held
Property: Given a live matching process, only a bounded ordinary record for the requested id is eligible, from creation inclusive to expiry exclusive, for at most a day.
Result: Equivalent for all unsigned timestamps. Omitting any eligibility guard admits a counterexample.
"""
from z3 import And, Bools, Ints, Not, Solver, sat, unsat


def main():
    created, now, expires, size = Ints("created now expires size")
    directory, regular, named = Bools("directory regular named")
    solver = Solver()
    for x in (created, now, expires, size):
        solver.add(x >= 0, x < 2**64)
    guards = [directory, regular, named, size <= 65536,
              expires - created <= 86400, now >= created, now < expires]
    eligible = And(*guards)
    expected = And(directory, regular, named, size <= 64 * 1024,
                   created <= now, now < expires, expires <= created + 24 * 3600)
    assert solver.check(eligible != expected) == unsat
    assert solver.check(eligible, expires == created + 86400, now == created) == sat
    for i in range(len(guards)):
        weakened = And(*(guards[:i] + guards[i + 1:]))
        assert solver.check(weakened, Not(expected)) == sat, guards[i]


if __name__ == "__main__":
    main()
