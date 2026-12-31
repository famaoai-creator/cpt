"""A write whose tool names the extension that asks for it is made for no one else.

Code: src/act.rs `terms`, `decide_request`, `deliver`, `pin`; src/cli/matters.rs `act_cmd` (`--ext`); src/connect.rs `asked_by`
Property: from the moment the operator declares `asked_by`, no write of that tool is made unless a program asked for it as that extension, by its accepted registration; whoever decides (a live rule or the person), whenever it was asked, and whatever a session writes into the envelope
Result: holds in every reachable state, and the extension's own write can still be made. Checking only when it is asked, checking only sessions, believing the envelope without its fingerprint, or believing a name with no accepted registration each give a counterexample

One write per asker. An action's envelope lies in a folder sessions may write; its fingerprint is
in cpt's own state. A decision in the model may always come out "yes": the limits are other models'.
"""

ASKERS = ("session", "matter", "program", "impostor", "ledger")  # impostor: names it, unaccepted
MUTANTS = ("only_when_asked", "only_sessions", "no_fingerprint", "any_name")


def explore(mutant=None):
    # declared, and per asker: None | (phase, name in the envelope, changed since, made after declaring)
    start = (False, (None,) * len(ASKERS))
    seen, todo, own = {start}, [start], False
    while todo:
        declared, writes = todo.pop()
        for who, w in zip(ASKERS, writes):
            if w and w[0] == "made" and w[3]:
                if who != "ledger":
                    return (declared, writes), len(seen), own
                own = True
        nexts = [(True, writes)]
        for i, who in enumerate(ASKERS):
            w, put = writes[i], lambda x, i=i: (declared, writes[:i] + (x,) + writes[i + 1:])  # noqa: E731
            allowed = lambda name, asker=who: not declared or name or mutant == "only_sessions" and asker != "session"  # noqa: E731
            if w is None:
                if who == "impostor" and mutant != "any_name":
                    continue  # refused before anything is written down
                name = who in ("ledger", "impostor")
                if allowed(name):
                    nexts += [put(("waits", name, False, False)), put(("made", name, False, declared))]
            elif w[0] == "waits":
                nexts.append(put(("waits", True, w[2] or not w[1], False)))  # a session writes the name in
                intact = not w[2] or mutant == "no_fingerprint"
                if intact and (mutant == "only_when_asked" or allowed(w[1])):
                    nexts.append(put(("made", w[1], w[2], declared)))
        for n in nexts:
            if n not in seen:
                seen.add(n)
                todo.append(n)
    return None, len(seen), own


if __name__ == "__main__":
    found, states, own = explore()
    assert found is None, found
    assert own, "the extension's own write is never made"
    for m in MUTANTS:
        assert explore(m)[0] is not None, m
    print(f"asked_by: holds in {states} states; {len(MUTANTS)} mutants rejected")
