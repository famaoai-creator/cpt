"""Standard Astra token charges across the long input threshold.

Code: crates/cpt-adapter/src/builtin/codex.rs CODEX_MODELS, crates/cpt-adapter/src/pricing.rs ListPrice::entry and cost
Property: The per-call price includes cache hits and writes in the 272k
    threshold and excludes output. The selected rate covers the whole call.
Result: Unsat over nonnegative integer counts and exact rational rates.
    Using only fresh tokens misses the surcharge for 272000 fresh tokens
    and one cache hit. Ignoring tiers misses it for 272001 fresh tokens.
"""
from z3 import If, Ints, RealVal, Solver, sat, unsat


if __name__ == "__main__":
    fresh, read, write, output = Ints("fresh read write output")
    total = fresh + read + write
    short = 8000 * fresh + 400 * read + 10000 * write
    expected = If(total > 272000,
                  16000 * fresh + 800 * read + 20000 * write + 60000 * output,
                  short + 40000 * output)
    for counted, example in [(total, None), (fresh, (272000, 1)), (0, (272001, 0))]:
        s = Solver()
        s.add(fresh >= 0, read >= 0, write >= 0, output >= 0)
        long = counted >= 272001
        charge = short * If(long, 2, 1) + 40000 * output * If(long, RealVal("1.5"), 1)
        s.add(charge != expected)
        if example:
            s.add(fresh == example[0], read == example[1], write == 0, output == 0)
        assert s.check() == (sat if example else unsat)
