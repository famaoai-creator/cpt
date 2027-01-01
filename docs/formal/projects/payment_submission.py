"""A payment that may have started is never started again, however an attempt is lost.

Code: projects/payment/src/ledger.rs `Payment::run`, `not_started`,
  `found_not_paid`, `ended`, `settle`, projects/payment/src/main.rs
  `execute`, `check`, projects/payment/src/method.rs `read_fate`, projects/browser/src/procedure.rs
  `call`, `answer`, projects/browser/extension/background.js `runProcedure`,
  projects/browser/extension/procedures/fregi-card.js
Property: over two attempts the button is pressed at most once, only on a matching page before the
  attempt's end, and nothing can be pressed once the payment is settled or was given back
Result: holds in every reachable state. Each mutant presses twice or presses the wrong page:
  a step reported as not started without being taken back; a claim given back before its end
  because cpt has no record yet; an unclear answer read as a failure; a method that does not
  look at the end of the attempt; a page that is not compared; a method that says it is done
  (`ended`) while its step may still be taken; "not paid" taken before the attempt's end; checking a manual handoff as a newly configured connector.

Steps of an attempt: claimed (stored), asked (cpt records the act; may wait for a decision),
queued in the mailbox, taken by the browser, pressed or refused by the page. The operator's
program may die, or sleep, before any of its steps; `check` may run at any time. A person
who says "not made" (`cpt act settle`, or `not_paid`) is taken to be right about what has
happened: that nothing more can happen is this program's to know. A plain connector is the same with no
mailbox: its contract is that an error means nothing was started.
"""

MUTANTS = ("no_take_back", "early_check", "unclear_is_failure", "no_end", "no_compare", "false_ended", "early_word", "changed_route")
LIVE = ("claimed", "waiting", "queued", "taken")


def explore(mutant=None):
    # ledger, current attempt, steps of the attempts, whether each one's end passed, presses, page
    start = ("planned", -1, ("none", "none"), (False, False), 0, True)
    todo, seen = [start], {start}
    while todo:
        state = todo.pop()
        ledger, now, steps, late, presses, page = state
        possible = any(s in LIVE and (not late[i] or mutant == "no_end") for i, s in enumerate(steps))
        if presses > 1 or (ledger == "bad page"):
            return False, len(seen)
        if ledger in ("settled", "planned") and possible:
            return False, len(seen)
        nexts = [(ledger, now, steps, late, presses, not page)]

        def put(i, step, ledger=ledger, presses=presses):
            nexts.append((ledger, now, steps[:i] + (step,) + steps[i + 1:], late, presses, page))

        if ledger == "planned" and now < 1:
            nexts.append(("running", now + 1, steps[:now + 1] + ("claimed",) + steps[now + 2:], late, presses, page))
            # A manual handoff can be paid immediately. It leaves no act. Later,
            # the same method name may be assigned to a connector.
            nexts.append(("running", now + 1, steps[:now + 1] + ("handed",) + steps[now + 2:], late, presses + 1, page))
        for i, step in enumerate(steps):
            end = late[i] and mutant != "no_end"
            if (step in LIVE or step == "handed") and not late[i]:
                nexts.append((ledger, now, steps, tuple(v or j == i for j, v in enumerate(late)), presses, page))
            if step == "claimed":
                put(i, "waiting")
            if step == "waiting":
                put(i, "error" if end else "queued")
                put(i, "error")  # withdrawn or refused
            if step == "queued":
                put(i, "error" if end else "taken")
                if mutant == "no_take_back":
                    nexts.append(("planned" if i == now and ledger == "running" else ledger, now, steps, late, presses, page))
                else:
                    put(i, "error")  # taken back under the mailbox's lock
            if step == "taken":
                if end or (not page and mutant != "no_compare"):
                    put(i, "error")
                elif not page:
                    put(i, "pressed", ledger="bad page")
                else:
                    put(i, "pressed", presses=presses + 1)
                put(i, "lost")  # the tab went away before the button
                put(i, "ended")  # its part is over and nothing was pressed (a file the bank never had)
        if ledger == "running":
            step = steps[now]
            gone = step == "error" or (step == "claimed" and (late[now] or mutant == "early_check"))
            gone = gone or (step in ("pressed", "lost") and mutant == "unclear_is_failure")
            # Someone looked, and nothing was made so far. `ended` is as good as late.
            done = late[now] or step == "ended" or mutant == "early_word"
            done = done or (mutant == "false_ended" and step == "queued")
            gone = gone or (step not in ("pressed", "handed") and done)
            if step == "handed" and late[now] and mutant == "changed_route":
                gone = True
            if gone:
                nexts.append(("planned", now, steps, late, presses, page))
            if late[now] or step == "ended":
                nexts.append(("settled", now, steps, late, presses, page))
        for n in nexts:
            if n not in seen:
                seen.add(n)
                todo.append(n)
    return True, len(seen)


if __name__ == "__main__":
    ok, states = explore()
    assert ok, states
    for m in MUTANTS:
        assert not explore(m)[0], m
    print(f"payment_submission: {states} states, one press at most; {len(MUTANTS)} mutants rejected")
