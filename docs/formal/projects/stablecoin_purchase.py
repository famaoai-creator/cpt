"""A purchase over x402 is made at most once, inside its window, and is never denied when it may be made.

Code: projects/x402/src/pay.rs `Buyer::execute`, `Buyer::signed`, `Buyer::send`, `Record::take`; projects/x402/src/evm.rs `nonce`; projects/x402/src/wire.rs `settled`
Property: for one attempt, asked once or twice, (a) the seller can have the transfer made at most once, (b) never at or after `expires`, (c) never when a call answered with an error, and (d) `reported` is said only of a transfer that was made
Result: holds in every reachable state, and a purchase can be reported. Calling the seller's refusal an error, taking no record of the attempt, a validity as long as the seller asks for, or believing a 200 each give a counterexample; with neither a record nor the attempt's own nonce the transfer is made twice

A signed transfer is the seller's to submit from the moment it is sent, whatever the seller
answers, until it ends. The token contract makes each nonce once and none that has ended. A call
may stop at any point (the program dies, the answer is lost). Limits: the seller's success is
taken as true, as x402 does; the clocks of the machine and the chain agree.
"""
END = 2  # `expires`; the seller would allow until 4
MUTANTS = ("refusal_is_error", "no_record", "no_record_random_nonce", "seller_s_validity", "believe_200")


def explore(mutant=None):
    recorded = mutant not in ("no_record", "no_record_random_nonce")
    # time, the attempt's record, transfers out {(nonce, before)}, nonces made, late, two calls
    start = (0, False, frozenset(), frozenset(), False, ("new", "new"))
    seen, todo, reported = {start}, [start], False
    while todo:
        now, record, out, made, late, calls = todo.pop()
        if len(made) > 1:
            return "made twice", len(seen), reported
        if late:
            return "made after the window", len(seen), reported
        if "error" in calls and made:
            return "an error, and made", len(seen), reported
        if "reported" in calls:
            if not made:
                return "reported, and not made", len(seen), reported
            reported = True
        nexts = [(now + 1, record, out, made, late, calls)] if now < 4 else []
        for nonce, before in out:
            if now < before and nonce not in made:
                nexts.append((now, record, out, made | {nonce}, now >= END, calls))
        for i, at in enumerate(calls):
            def to(state, record=record, out=out):
                return now, record, out, made, late, calls[:i] + (state,) + calls[i + 1:]  # noqa: B023
            nonce = i if mutant == "no_record_random_nonce" else 0
            if at == "new":
                nexts.append(to("unknown") if record and recorded else to("taken", record=True))
            elif at == "taken":
                nexts += [to("error"), to("dead")]  # the price changed, the seller is away, ...
                if now < END:
                    nexts.append(to("signed"))
            elif at == "signed":
                before = 4 if mutant == "seller_s_validity" else END
                nexts += [to("dead"), to("sent", out=out | {(nonce, before)})]
            elif at == "sent":
                # The answer is lost, a refusal, or a 200 that says nothing of the settlement.
                nexts += [to("unknown"), to("error" if mutant == "refusal_is_error" else "unknown")]
                if nonce in made or mutant == "believe_200":
                    nexts.append(to("reported"))
        for n in nexts:
            if n not in seen:
                seen.add(n)
                todo.append(n)
    return None, len(seen), reported


if __name__ == "__main__":
    found, states, reported = explore()
    assert found is None, found
    assert reported, "no purchase is ever reported"
    said = {m: explore(m)[0] for m in MUTANTS}
    assert all(said.values()), said
    assert said["no_record"] == "an error, and made"
    print(f"stablecoin_purchase: holds in {states} states; {len(MUTANTS)} mutants rejected ({said})")
