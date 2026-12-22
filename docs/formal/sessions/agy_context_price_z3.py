"""Standard Antigravity CLI / Gemini token charges across models, modes, and thresholds.

Code: crates/cpt-adapter/src/builtin/agy.rs AGY_MODELS, crates/cpt-adapter/src/pricing.rs ListPrice::entry and cost
Property: Gemini 4 and Gemini Helium keep flat rates across their 1M context window
    (no 200k surcharge), use 0.05x cache read and 1.25x cache write, scale token rates
    by 1.1x on non-global endpoints and 0.5x on Batch, and bill Google Search grounding
    at $14 per 1000 queries. Partner Claude 5.5 models exposed through agy match
    Anthropic's 0.05x cache read, 1.25x 5m cache write, and 2x 1h cache write rates.
    Gemini 3.1 Pro applies 2x input/cache and 1.5x output when
    input + cache_read + cache_write > 200000.
Result: Unsat over nonnegative integer counts and exact rational rates. Applying a
    200k surcharge to Gemini 4 fails at 200001 fresh tokens; applying Gemini 3 cache
    multipliers (0.1x read / 1.0x write) to Gemini Helium fails when cache tokens > 0;
    omitting cache tokens from Gemini 3.1 Pro's threshold misses the surcharge for
    200000 fresh + 1 cache read; ignoring Gemini 3.1 Pro's tier misses it for 200001
    fresh tokens.
"""
from z3 import If, Ints, RealVal, Solver, sat, unsat


if __name__ == "__main__":
    fresh, read, write, write_1h, output, searches = Ints("fresh read write write_1h output searches")
    total_input = fresh + read + write

    # gemini-4-neon: 3000 / 150 / 3750 / 15000 nanodollars per token (flat across 1M),
    # plus $14 per 1000 grounding queries = 14_000_000 nanodollars per search.
    neon_base = 3000 * fresh + 150 * read + 3750 * write + 15000 * output
    neon_geo_batch = neon_base * RealVal("11") / 10 * RealVal("1") / 2 + 14_000_000 * searches
    s = Solver()
    s.add(fresh >= 0, read >= 0, write >= 0, output >= 0, searches >= 0)
    # No 200k surcharge for Gemini 4, and exact rational scaling matches.
    expected = (
        (3000 * RealVal("11") / 20) * fresh
        + (150 * RealVal("11") / 20) * read
        + (3750 * RealVal("11") / 20) * write
        + (15000 * RealVal("11") / 20) * output
        + 14_000_000 * searches
    )
    s.add(neon_geo_batch != expected)
    assert s.check() == unsat

    # Counterexample: wrongly applying a 2x long-context tier at >200k to Gemini 4 fails.
    s = Solver()
    s.add(fresh == 200001, read == 0, write == 0, output == 0, searches == 0)
    wrong_tiered = If(total_input > 200000, neon_base * 2, neon_base)
    s.add(wrong_tiered != neon_base)
    assert s.check() == sat

    # gemini-helium: 1500 / 75 / 1875 / 7500 nanodollars per token (flat across 1M),
    # plus $14 per 1000 grounding queries = 14_000_000 nanodollars per search.
    helium_base = 1500 * fresh + 75 * read + 1875 * write + 7500 * output
    helium_geo_batch = helium_base * RealVal("11") / 10 * RealVal("1") / 2 + 14_000_000 * searches
    s = Solver()
    s.add(fresh >= 0, read >= 0, write >= 0, output >= 0, searches >= 0)
    expected_he = (
        (1500 * RealVal("11") / 20) * fresh
        + (75 * RealVal("11") / 20) * read
        + (1875 * RealVal("11") / 20) * write
        + (7500 * RealVal("11") / 20) * output
        + 14_000_000 * searches
    )
    s.add(helium_geo_batch != expected_he)
    assert s.check() == unsat

    # Counterexample: wrongly applying Gemini 3 cache rates (0.1x read / 1.0x write) to gemini-helium fails.
    s = Solver()
    s.add(fresh == 0, read == 1, write == 1, output == 0, searches == 0)
    wrong_he_g3 = 1500 * fresh + 150 * read + 1500 * write + 7500 * output
    s.add(wrong_he_g3 != helium_base)
    assert s.check() == sat

    # Partner Claude 5.5 models exposed through agy match Anthropic multipliers:
    # 0.05x cache read, 1.25x 5m write, 2x 1h write, 5x completion.
    for prompt, r_rate, w5_rate, w1h_rate, out_rate in [
        (4000, 200, 5000, 8000, 20000),  # claude-opus-5-5
        (2000, 100, 2500, 4000, 10000),  # claude-sonnet-5-5
    ]:
        s = Solver()
        s.add(fresh >= 0, read >= 0, write >= 0, write_1h >= 0, output >= 0)
        listed = prompt * fresh + r_rate * read + w5_rate * write + w1h_rate * write_1h + out_rate * output
        derived = (
            prompt * fresh
            + (prompt * RealVal("1") / 20) * read
            + (prompt * RealVal("5") / 4) * write
            + (prompt * 2) * write_1h
            + (prompt * 5) * output
        )
        s.add(listed != derived)
        assert s.check() == unsat

    # gemini-3.1-pro: 2000 / 200 / 2000 / 12000 nanodollars; >200k -> 2x input/cache, 1.5x output.
    pro_short = 2000 * fresh + 200 * read + 2000 * write
    pro_expected = If(
        total_input > 200000,
        4000 * fresh + 400 * read + 4000 * write + 18000 * output,
        pro_short + 12000 * output,
    )
    for counted, example in [(total_input, None), (fresh, (200000, 1)), (0, (200001, 0))]:
        s = Solver()
        s.add(fresh >= 0, read >= 0, write >= 0, output >= 0)
        long_ctx = counted > 200000
        charge = pro_short * If(long_ctx, 2, 1) + 12000 * output * If(long_ctx, RealVal("3") / 2, 1)
        s.add(charge != pro_expected)
        if example:
            s.add(fresh == example[0], read == example[1], write == 0, output == 0)
        assert s.check() == (sat if example else unsat)
