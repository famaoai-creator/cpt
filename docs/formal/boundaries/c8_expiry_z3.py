"""C8: a compartment's until and grace in time (Z3). src/expiry.rs `phase`, src/clock.rs
`today`, src/access.rs `decide`, src/run.rs `plan`, src/hook.rs `role_of`.

Days are integers. A label has `until` = u and `grace` = g >= 0 days. On a day `today`:
  Open   today <= u          (everything, as any active compartment)
  Grace  u < today <= u + g  (its own sessions read; no write, no shell, no connection, no agreement)
  Ended  u + g < today       (nothing)
`today` is `clock::today`: the later of the machine's clock and the day of the audit log's last
line. A decision that refuses (Grace's write, Ended's anything) is written to the log, dated by
that same `today`; the log only grows.

Claims, for every u, g, clock readings and logs:
  1. once a refusal was logged on a day the compartment had ended, no later decision opens it
     again (nor puts it back in its grace), whatever the clock says then;
  2. the end (`end`: stop or close, in the tick) runs only past the grace: never on a day the
     compartment is open or in its grace;
  3. what a session may do only shrinks as the days go: Open > Grace > Ended, in that order.

Known-bad variant: `today` as the clock alone (no log floor): a clock set back reopens it.
"""
import sys
from z3 import And, If, Implies, Int, Not, Or, Solver, unsat

OPEN, GRACE, ENDED = 2, 1, 0  # what may be done: more is larger


def phase(today, u, g):
    return If(today <= u, OPEN, If(today <= u + g, GRACE, ENDED))


def proved(name, claim, *facts):
    s = Solver()
    s.add(*facts)
    s.add(Not(claim))
    r = s.check()
    print(f"  {'OK  ' if r == unsat else 'FAIL'} {name}{'' if r == unsat else ': ' + str(s.model())}")
    return r == unsat


def main():
    u, g = Int("until"), Int("grace")
    c1, c2 = Int("clock1"), Int("clock2")  # the machine's clock at two decisions (it may go back)
    l1, l2 = Int("logged1"), Int("logged2")  # the log's last day before each decision
    base = [g >= 0]
    ok = True
    print("C8 a compartment's until and grace in time")

    # The fix: today = max(clock, log); the first decision's refusal is logged on its today.
    t1 = If(c1 >= l1, c1, l1)
    floor2 = [l2 >= t1]  # the log grew by the refusal dated t1
    t2 = If(c2 >= l2, c2, l2)
    ok &= proved(
        "1. an ended compartment stays ended, whatever the clock",
        Implies(phase(t1, u, g) == ENDED, phase(t2, u, g) == ENDED),
        *base, *floor2,
    )
    ok &= proved(
        "1'. a compartment in its grace never opens again",
        Implies(phase(t1, u, g) == GRACE, phase(t2, u, g) != OPEN),
        *base, *floor2,
    )

    # Before: today = the clock alone.
    bad = proved(
        "before: today as the clock alone (expect a counterexample)",
        Implies(phase(c1, u, g) == ENDED, phase(c2, u, g) == ENDED),
        *base,
    )
    ok &= not bad

    # 2. The tick runs the end only on an Ended day.
    today = Int("today")
    ok &= proved("2. the end runs only past the grace", Implies(phase(today, u, g) == ENDED, And(today > u + g, today > u)), *base)
    ok &= proved("2'. not on the last day, nor within the grace", Implies(Or(today <= u, And(today > u, today <= u + g)), phase(today, u, g) != ENDED), *base)

    # 3. Days only take away.
    a, b = Int("a"), Int("b")
    ok &= proved("3. what a session may do only shrinks as the days go", Implies(a <= b, phase(b, u, g) <= phase(a, u, g)), *base)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
