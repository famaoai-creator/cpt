"""Comparing recorded mean costs with bounded relative error.

Code: eval/queue_compare.py mean_change, compare
Property: if each nonnegative mean has at most 1e-13 relative error, a true tie or
    increase cannot prompt a cheaper-route trial. Missing or blocked comparisons never qualify.
Result: unsatisfiable violation over real means under this error assumption. Without
    the tolerance a tie may appear cheaper. This does not bound actual pricing errors.
"""
from z3 import Abs, And, Bools, If, Not, Or, RealVal, Reals, Solver, sat, unsat


def check():
    x, y, before, after = Reals("x y before after")
    complete, clear = Bools("complete clear")
    error = RealVal("0.0000000000001")
    tolerance = RealVal("0.000000000001")
    s = Solver()
    s.add(x >= 0, y >= 0, Abs(before - x) <= error * x, Abs(after - y) <= error * y)
    close = Abs(after - before) <= tolerance * If(before >= after, before, after)
    lower = If(close, 0, after - before) < 0
    invalid = Or(y >= x, Not(complete), Not(clear))
    assert s.check(complete, clear, lower, invalid) == unsat
    assert s.check(complete, clear, lower, y * 2 == x, x > 0) == sat
    assert s.check(complete, clear, after < before, x == y) == sat
    assert s.check(clear, lower, invalid) == sat
    assert s.check(complete, lower, invalid) == sat


if __name__ == "__main__":
    check()
