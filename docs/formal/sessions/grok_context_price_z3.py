"""Standard Grok Build token charges across the long input threshold.

Code: crates/cpt-adapter/src/builtin/grok.rs GROK_MODELS, crates/cpt-adapter/src/pricing.rs ListPrice::entry and cost
Property: The per-call price includes cache hits in the 200k threshold and
    scales every rate (input, cache, output) by the same factor. Standard is
    2× from 200000; Fast listed rates scale by 1.5 from 200000.
Result: Unsat over nonnegative integer counts and exact rational rates.
    Using only fresh tokens misses the surcharge for 199999 fresh tokens and
    one cache hit. Ignoring the Fast 1.5× misses it for 200000 fresh tokens.
"""
from z3 import If, Ints, RealVal, Solver, sat, unsat


if __name__ == "__main__":
    fresh, read, output = Ints("fresh read output")
    total = fresh + read
    # grok-4.7-build: 2000 / 500 / 6000 nanodollars per token → per-token micros.
    short = 2000 * fresh + 500 * read + 6000 * output
    expected = If(total >= 200000, short * 2, short)
    for counted, example in [(total, None), (fresh, (199999, 1)), (0, (200000, 0))]:
        s = Solver()
        s.add(fresh >= 0, read >= 0, output >= 0)
        long = counted >= 200000
        charge = short * If(long, 2, 1)
        s.add(charge != expected)
        if example:
            s.add(fresh == example[0], read == example[1], output == 0)
        assert s.check() == (sat if example else unsat)

    # grok-4.7-build-fast listed rates; long context is 1.5× those rates.
    fast_short = 4000 * fresh + 1000 * read + 12000 * output
    fast_expected = If(total >= 200000, fast_short * RealVal("3") / 2, fast_short)
    s = Solver()
    s.add(fresh >= 0, read >= 0, output >= 0)
    charge = fast_short * If(total >= 200000, RealVal("3") / 2, 1)
    s.add(charge != fast_expected)
    assert s.check() == unsat
    s = Solver()
    s.add(fresh == 200000, read == 0, output == 0)
    # Doubling Fast's listed rates (as if long_scale_halves were 4) is wrong.
    s.add(fast_short * 2 != fast_expected)
    assert s.check() == sat
