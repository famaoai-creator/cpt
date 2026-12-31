"""What rules let writes spend in a period never passes the limit in force.

Code: src/spend.rs `Limit::over`, `Limit::takes`; src/autonomy/decide.rs `record`; src/autonomy/kernel.rs `decide`; src/autonomy/matching.rs `matches`
Property: with two processes that decide writes at once, a rule rewritten between any two of their steps, writes that fail, and the clock passing midnight or set back, the amounts rules decided for a day (and a month) in one compartment and currency are at most the limit of the rule that decided the last of them; and a write that pays someone the rule does not name, or that only a rule without a limit takes, is never decided by a rule
Result: holds in every reachable state. Counting before the lock only, counting by the rule's id, giving a failed write's amount back, forgetting later days when the clock is set back, or checking only the first payee each give a counterexample

One step is one lock: `consider` reads the ledger without it, `record` counts again and appends
under it. Amounts are 1 to 2, the day's limit 3, the month's 4 (two days). A write whose outcome is
an error may have been paid all the same: only the person knows, so its amount stays counted.
"""

DAY, MONTH = 3, 4
WRITES = ((2, ("a",)), (2, ("a",)), (1, ("a", "x")), (1, ("a",)))  # amount, payees; the rule names a
MUTANTS = ("count_before_lock", "count_by_rule", "give_back", "clock_back_forgets", "first_payee")


def over(ledger, amount, today, rule, mutant):
    def since(first):
        def counts(row):
            day, r, _, failed = row[0], row[1], row[2], row[3]
            if mutant == "count_by_rule" and r != rule or mutant == "give_back" and failed:
                return False
            return day == first if mutant == "clock_back_forgets" and first == today else day >= first
        return sum(row[2] for row in ledger if counts(row))
    return since(today) + amount > DAY or since(0) + amount > MONTH


def bad(ledger):
    # A failed write may have been paid: it counts here whatever the code does.
    days = {row[0] for row in ledger}
    return any(sum(r[2] for r in ledger if r[0] == d) > DAY for d in days) or sum(r[2] for r in ledger) > MONTH or any(r[4] for r in ledger)


def explore(mutant=None):
    # Processes: (the write it decides, None or ready). Ledger rows: day, rule, amount, failed, stranger.
    start = ((None, None), 0, 0, 0, ())
    seen, todo = {start}, [start]
    while todo:
        ready, nth, rule, today, ledger = todo.pop()
        if bad(ledger):
            return (ready, nth, rule, today, ledger), len(seen)
        nexts = []
        for i in (0, 1):
            put = lambda x, i=i: tuple(x if j == i else r for j, r in enumerate(ready))  # noqa: E731
            if ready[i] is None and nth < len(WRITES):  # consider, on what the ledger says now
                amount, to = WRITES[nth]
                takes = to[0] == "a" if mutant == "first_payee" else all(p == "a" for p in to)
                ok = takes and not over(ledger, amount, today, rule, mutant)
                nexts.append((put(nth) if ok else ready, nth + 1, rule, today, ledger))
            if ready[i] is not None:  # record, under the lock
                amount, to = WRITES[ready[i]]
                if mutant == "count_before_lock" or not over(ledger, amount, today, rule, mutant):
                    nexts.append((put(None), nth, rule, today, ledger + ((today, rule, amount, False, "x" in to),)))
                else:
                    nexts.append((put(None), nth, rule, today, ledger))
        for n, row in enumerate(ledger):
            if not row[3]:  # its call came back with an error
                nexts.append((ready, nth, rule, today, ledger[:n] + ((*row[:3], True, row[4]),) + ledger[n + 1:]))
        if rule == 0:
            nexts.append((ready, nth, 1, today, ledger))  # rewritten: a new id
        nexts.append((ready, nth, rule, 1 - today, ledger))  # midnight, or the clock set back
        for n in nexts:
            if n not in seen:
                seen.add(n)
                todo.append(n)
    return None, len(seen)


if __name__ == "__main__":
    found, states = explore()
    assert found is None, found
    for m in MUTANTS:
        assert explore(m)[0] is not None, m
    print(f"spend_limit: holds in {states} states; {len(MUTANTS)} mutants rejected")
