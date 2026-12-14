"""Bound signed time offsets before computing seconds.

Code: src/autonomy/zone.rs parse_tz; src/templates.rs check_inputs
Property: Once the outer sign has been consumed, the decimal components
    are nonnegative. Conversion to seconds fits in i64 and preserves sign.
Result: Unsat for validated components. Previously the parsed hour could
    be i64::MIN, overflowing multiplication before the offset was applied.
"""
from z3 import Ints, Or, Solver, sat, unsat

if __name__ == "__main__":
    h, m, sign = Ints("h m sign")
    seconds = h * 3600 + m * 60
    lower, upper = -(2**63), 2**63 - 1
    for old in (True, False):
        s = Solver()
        s.add(Or(sign == -1, sign == 1), h >= lower, h <= 14, m >= lower, m <= 59)
        if old:
            s.add(h == lower, m == 0)
        else:
            s.add(h >= 0, m >= 0)
        s.add(Or(h * 3600 < lower, m * 60 < lower, seconds < 0,
                 seconds > upper, sign * seconds < lower, sign * seconds > upper))
        assert s.check() == (sat if old else unsat)
