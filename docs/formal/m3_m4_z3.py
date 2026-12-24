"""M3 and M4, proved with Z3.

M3 (src/capture.rs Segment::running(), src/seam/media.rs collect_until and src/seam/audio.rs forward_pcm):
  The capture loop calls running() at times c_0 < c_1 < ..., each gap at most POLL ms
  (100 ms recheck + one 10 ms sleep). running() checks the compartment hold every call, and
  the rule's goes_on (rule:<id>, decision:record, Cedar forbid, rule_accepted) only when
  >= 1000 ms passed since it last ran (the first call always runs it).
  Claim: a hold on decision:record (or the rule) placed at time h, while the segment records,
  stops it at the first goes_on run at or after h, and that run is at most 1000 + POLL ms
  after h. Before the fix (no goes_on in running()), nothing stops it before the segment
  ends (up to 300 s).

M4 (src/autonomy/decide.rs goes_on):
  decided_today given to Cedar for a running recording must be the number of OTHER live
  decisions of the rule today (what consider saw when it decided, plus later ones).
  Code: count(today) - [the newest live decision on this subject is dated today].
  Uniqueness (one live decision per subject) is M2's I1. Before the fix it always
  subtracted 1.
"""
import sys
from z3 import And, Bool, BoolVal, If, Implies, Int, Not, Or, Solver, Sum, sat, unsat

POLL = 110
N = 40  # polls unrolled: 40 x 110 ms covers well over a second either side of the hold


def m3(with_goes_on=True):
    c = [Int(f"c{i}") for i in range(N)]      # times running() is called
    g = [Int(f"g{i}") for i in range(N)]      # time goes_on last ran, after call i
    ran = [Bool(f"ran{i}") for i in range(N)] # goes_on ran at call i
    h = Int("h")
    s = Solver()
    s.add(c[0] == 0)
    for i in range(1, N):
        s.add(c[i] > c[i - 1], c[i] - c[i - 1] <= POLL)
    s.add(ran[0] == BoolVal(with_goes_on), g[0] == 0)
    for i in range(1, N):
        s.add(ran[i] == And(BoolVal(with_goes_on), c[i] - g[i - 1] >= 1000))
        s.add(g[i] == If(ran[i], c[i], g[i - 1]))
    s.add(h >= 0, h + 1000 + POLL <= c[N - 1])  # the hold comes while the unrolled run lasts
    # Negation of the claim: some call at or before h + 1000 + POLL ... no goes_on run in [h, h+1000+POLL].
    s.add(And([Implies(And(c[i] >= h, c[i] <= h + 1000 + POLL), Not(ran[i])) for i in range(N)]))
    return s.check()


def m4(fixed=True, size=6):
    """Ledger of `size` live decisions of the rule: today[i], this[i] (on this subject),
    with at most one on this subject (M2 I1). The newest live decision on the subject is the
    one with this[i]."""
    today = [Bool(f"t{i}") for i in range(size)]
    this = [Bool(f"s{i}") for i in range(size)]
    s = Solver()
    s.add(Sum([If(x, 1, 0) for x in this]) <= 1)
    count_today = Sum([If(t, 1, 0) for t in today])
    started_today = Or([And(this[i], today[i]) for i in range(size)])
    code = count_today - If(started_today, 1, 0) if fixed else count_today - 1
    others_today = Sum([If(And(today[i], Not(this[i])), 1, 0) for i in range(size)])
    s.add(Or([x for x in this]))  # the recording's own decision is in the ledger
    s.add(code != others_today)
    return s.check(), (s.model() if s.check() == sat else None), today, this


if __name__ == "__main__":
    ok = True
    print("M3 a hold stops a rule's recording while it records (Z3, all poll timings)")
    r = m3(True)
    print(f"  {'OK  ' if r == unsat else 'FAIL'} as merged: goes_on runs within {1000 + POLL} ms of any hold ({'proved: no counterexample' if r == unsat else 'counterexample found'})")
    ok &= r == unsat
    r = m3(False)
    print(f"  {'OK  ' if r == sat else 'FAIL'} before the fix (expect a counterexample): {'counterexample found: no check sees the hold' if r == sat else 'none?'}")
    ok &= r == sat
    print("M4 decided_today for a running recording (Z3, ledgers of up to 6 live decisions)")
    r, _, _, _ = m4(True)
    print(f"  {'OK  ' if r == unsat else 'FAIL'} as merged: equals the other live decisions today ({'proved' if r == unsat else 'counterexample'})")
    ok &= r == unsat
    r, model, today, this = m4(False)
    if r == sat:
        row = [("this" if model.eval(this[i]) else "other") + ("@today" if model.eval(today[i]) else "@yesterday") for i in range(len(today))]
        print(f"  OK   before the fix (expect a counterexample): {row}")
    else:
        print("  FAIL before the fix: no counterexample?")
    ok &= r == sat
    sys.exit(0 if ok else 1)
