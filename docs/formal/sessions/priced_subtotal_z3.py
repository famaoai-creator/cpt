"""Known charges in a partially priced cost report.

Code: src/usage.rs report, src/budget.rs standing, src/cli/setup.rs cost_cmd
Property: For nonnegative charges, aggregating two groups preserves known
    spending and remaining budget even if one group has missing rates.
Result: Unsat for the new rule over exact reals. The old rule drops a
    known charge of 30 when another model lacks a price. Launch refusal
    for unpriced usage remains independent of the subtotal.
"""
from z3 import Bool, If, Not, Or, Reals, Solver, sat, unsat


if __name__ == "__main__":
    a, b, limit = Reals("a b limit")
    missing = Bool("missing")
    for old in (False, True):
        s = Solver()
        s.add(a >= 0, b >= 0, limit >= 0)
        known = a + If(missing, 0, b)
        grouped = If(missing, 0, a + b) if old else a + If(Not(missing), b, 0)
        s.add(Or(grouped != known, limit - grouped != limit - known))
        if old:
            s.add(a == 30, missing)
        assert s.check() == (sat if old else unsat)
