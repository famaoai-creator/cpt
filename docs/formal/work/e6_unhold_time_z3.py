"""E6 (Z3): the time test of unheld_after, for any times (src/matter.rs unheld_after;
src/act.rs finish). E2a checks it over every interleaving with a clock of a few seconds;
this proves it for every time.

Real times (reals): the write is asked at q, its answer comes at f (q <= f), the person
lifts the matter's hold at u. The log and the fate keep whole seconds: floor(.) of each, the
clock never going back. unheld_after(at) is true when floor(u) compared with `at`.
  old:   at = floor(q) (finish kept the time it was asked), test floor(u) >= at
  fixed: at = floor(f) (the time the answer came),         test floor(u) >  at
Property: when unheld_after is true, the unhold came after the answer (u > f): the person
lifted a hold knowing the error, so asking the write again is theirs.
"""
import sys

from z3 import Implies, Not, Real, Solver, ToInt, sat, unsat


def counterexample(old):
    q, f, u = Real("q"), Real("f"), Real("u")
    s = Solver()
    s.add(q >= 0, q <= f, u >= 0)
    if old:
        passes = ToInt(u) >= ToInt(q)
    else:
        passes = ToInt(u) > ToInt(f)
    s.add(Not(Implies(passes, u > f)))
    r = s.check()
    return r, (s.model() if r == sat else None)


if __name__ == "__main__":
    ok = True
    print("E6 unheld_after: an unhold counts only after the answer came")
    r, m = counterexample(old=True)
    if r == sat:
        print(f"  FAIL before the fix (expected): asked at {m.eval(Real('q'))}, answered at {m.eval(Real('f'))}, unhold at {m.eval(Real('u'))}")
    else:
        print("  ?? before the fix: no counterexample found")
        ok = False
    r, _ = counterexample(old=False)
    if r == unsat:
        print("  OK   as fixed: proved for every time (the negation is unsat)")
    else:
        print("  FAIL as fixed: a counterexample exists")
        ok = False
    sys.exit(0 if ok else 1)
