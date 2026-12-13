"""Ordering intake items with and without a deadline.

Code: src/triage.rs list
Property: Dated items precede undated ones, earlier dates win, and ties
    use the numeric recording time. Fixed-width dates have ordinal order.
Result: No violation for any pair of integer timestamps. The previous
    concatenated key orders 100 before 99 at the same deadline.
"""
from z3 import And, If, Ints, Not, Or, Solver, unsat


def before(left, right):
    result = False
    for a, b in reversed(list(zip(left, right))):
        result = Or(a < b, And(a == b, result))
    return result


if __name__ == "__main__":
    # Zero represents None. Positive integers rank YYYY-MM-DD strings.
    a, b, t, u = Ints("a b t u")
    left = (If(a == 0, 1, 0), a, t)
    right = (If(b == 0, 1, 0), b, u)
    expected = If(a == b, t < u, And(a > 0, Or(b == 0, a < b)))
    solver = Solver()
    solver.add(a >= 0, b >= 0, Not(before(left, right) == expected))
    assert solver.check() == unsat
    old = lambda at: "2026-12-10" + str(at)
    assert old(100) < old(99)
