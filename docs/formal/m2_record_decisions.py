"""M2: a record rule's decisions (src/autonomy/decide.rs consider = gather + src/autonomy/kernel.rs
decide, src/autonomy/decide.rs record, src/cli/decide.rs).

Processes (ticks) decide events concurrently. Each:
  consider  (no lock; gather reads the facts, kernel::decide decides on them):
            held? -> person; not_after_rule_accept? -> person; today's live >= daily? -> person
  record    (under the autonomy lock, atomic): held? -> person;
            a live decision on this subject already? -> Live again (nothing written);
            today's live >= daily? -> person; else append Live + one "decided" audit row -> Live fresh
  start     capture writes "capture-record-start" when the start is fresh.
The person may hold decision:record at any moment.

Events: m1, m2 accepted by a person; m3 accepted by a rule (the record rule has no
rule_accepted). Two processes race on m1. daily = 1.

Invariants:
  I1 one live ledger entry per event          I2 one "decided" row per event
  I3 one "capture-record-start" row per event I4 live events today <= daily
  I5 no live outcome for a event a rule accepted (rule_accepted = false)
  I6 no live outcome from a record that ran after the hold
`old=True` is the code before the fix: a second start was also fresh (fresh = true always).
"""
import sys
from explore import check, report

DAILY = 1
RULE_ACCEPTED_OK = False
PROCS = (("P1", "m1"), ("P2", "m1"), ("P3", "m2"), ("P4", "m3"))
ACCEPTED_BY = {"m1": "person:p", "m2": "person:p", "m3": "policy:agenda"}


def model(old=False):
    # state: (held, ledger(tuple of subjects), decided_rows, start_rows, pcs, outcomes)
    init = (False, (), (), (), tuple("consider" for _ in PROCS), tuple("" for _ in PROCS))

    def actions(s):
        held, ledger, decided, starts, pcs, outs = s
        out = []
        if not held:
            out.append(("person: cpt hold decision:record", (True,) + s[1:]))
        for k, (p, m) in enumerate(PROCS):
            pc = pcs[k]

            def go(new_pc, outcome=None, *, ledger=ledger, decided=decided, starts=starts, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1 :]
                outs2 = outs[:k] + ((outcome if outcome is not None else outs[k]),) + outs[k + 1 :]
                out.append((f"{p}({m}): {label}", (held, ledger, decided, starts, pcs2, outs2)))

            if pc == "consider":
                rule_accepted = not ACCEPTED_BY[m].startswith("person:")
                if held:
                    go("done", "person", label="consider: held")
                elif rule_accepted and not RULE_ACCEPTED_OK:
                    go("done", "person", label="consider: a rule accepted it")
                elif len(ledger) >= DAILY:
                    go("done", "person", label="consider: daily reached")
                else:
                    go("record", label="consider: the rule decides")
            elif pc == "record":
                if held:
                    go("done", "person", label="record: held")
                elif m in ledger:
                    go("start", "live-again", label="record: already decided (again)")
                elif len(ledger) >= DAILY:
                    go("done", "person", label="record: daily reached")
                else:
                    go("start", "live-fresh", ledger=ledger + (m,), decided=decided + (m,), label="record: decided live")
            elif pc == "start":
                fresh = old or outs[k] == "live-fresh"
                go("done", starts=starts + ((m,) if fresh else ()), label="capture-record-start" if fresh else "start: not fresh, no row")
        return out

    def invariant(s):
        held, ledger, decided, starts, pcs, outs = s
        for m in ACCEPTED_BY:
            if ledger.count(m) > 1:
                return f"I1: {m} decided live {ledger.count(m)} times"
            if decided.count(m) > 1:
                return f"I2: {decided.count(m)} decided rows for {m}"
            if starts.count(m) > 1:
                return f"I3: {starts.count(m)} capture-record-start rows for {m}"
        if len(set(ledger)) > DAILY:
            return f"I4: {len(set(ledger))} events live today, daily is {DAILY}"
        for (p, m), o in zip(PROCS, outs):
            if o.startswith("live") and not ACCEPTED_BY[m].startswith("person:") and not RULE_ACCEPTED_OK:
                return f"I5: {p} records {m}, which a rule accepted"
        return None

    return init, actions, invariant


def hold_is_respected():
    """I6, as a property of the record step: whenever record runs with the hold set, it ends
    in person. Checked over all reachable states by tagging the step."""
    init, actions, _ = model()

    def actions6(s):
        res = []
        for label, t in actions(s):
            if s[0] and "record:" in label and "held" not in label:
                t = ("VIOLATION", label)
            res.append((label, t))
        return [] if s[0] == "VIOLATION" else res

    return check(init, actions6, lambda s: "I6: a record ran under the hold and did not refuse" if s[0] == "VIOLATION" else None)


if __name__ == "__main__":
    ok = True
    print("M2 record decisions: two ticks start one event; hold; daily; who accepted")
    ok &= not report("before the fix (expect a counterexample: two start rows)", check(*model(old=True)))
    ok &= report("as merged: I1-I5", check(*model()))
    ok &= report("as merged: I6", hold_is_respected())
    sys.exit(0 if ok else 1)
