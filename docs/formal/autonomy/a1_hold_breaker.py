"""A1: holds, breakers and the shadow->live gate against rules deciding at once
(src/autonomy/decide.rs consider = gather + src/autonomy/kernel.rs decide, src/autonomy/decide.rs
record, src/autonomy/oversight.rs check/failures_in_a_row,
src/autonomy/holds.rs hold, src/cli/decide.rs by_rule).

Steps, one atomic thing each (the autonomy lock is `<state>/autonomy/.lock`):
  T1, T2  two ticks deciding two subjects of one live rule (a non-record decision, daily = 1,
          the pack's shadow_agreed_min = 1):
    consider  (no lock) reads holds and the ledger (gather), then decides on them (kernel::decide):
              held -> person; agreed in a row < min -> shadow; today's live >= daily -> person;
              else Ready{live}
    keys      (no lock, minutes) the keys turn: nothing shared changes
    record    (locked) held? -> person; [fixed: agreed in a row < min -> shadow];
              today's live >= daily -> person; else append a live row -> Live
    effect    only after Live (the caller acts: deliver, dispatch, answer)
  P  the person:
    hold      (locked) `cpt hold decision:<d>`
    disagree  (locked) `person_decided`: a pending shadow decision of the rule decided otherwise:
              the agreement streak breaks
    check     `cpt autonomy check <n> disagree` on a sampled live decision (breaker
              disagreements = 1). Before the fix: check1 (locked: mark it, count, it trips)
              then check2 (locked again, in `hold`: rule:<id> held); a crash may come between.
              Fixed: one locked section that writes the hold first, then the ledger; a crash
              may come between those two writes.
Model 2, the failures breaker (failures_in_a_row, failures = 1): before the fix a run's
failure is fail1 (locked: count it) then fail2 (locked: hold rule:<id>); fixed, one locked
section writes the hold, then the count. A later success resets the count.

Invariants:
  H  no live row is appended while a hold covers it
  B  no live row is appended once the breaker has tripped (the disagreement or the failure
     that reaches the limit is written)
  B' when everything has stopped, a tripped breaker holds the rule
  S  no live row is appended while the agreement streak is below the pack's minimum
  D  live rows today <= daily
  E  an effect only follows a Live outcome
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DAILY = 1
PROCS = ("T1", "T2")


def model(split_check=False, recheck_hold=True, recheck_streak=True):
    # state: (hold_dec, hold_rule, tripped, streak_ok, live_rows, person_pc, pcs, readies, bad)
    #   person_pc: "start" | "check2" | "crashed" | "done" (the check; hold/disagree are free)
    init = (False, False, False, True, 0, "start", ("consider",) * len(PROCS), ("",) * len(PROCS), "")

    def actions(s):
        hold_dec, hold_rule, tripped, streak, live, ppc, pcs, rd, bad = s
        if bad:
            return []
        out = []

        def st(**kw):
            d = dict(hold_dec=hold_dec, hold_rule=hold_rule, tripped=tripped, streak=streak, live=live, ppc=ppc, pcs=pcs, rd=rd, bad=bad)
            d.update(kw)
            return (d["hold_dec"], d["hold_rule"], d["tripped"], d["streak"], d["live"], d["ppc"], d["pcs"], d["rd"], d["bad"])

        if not hold_dec:
            out.append(("P: cpt hold decision:d", st(hold_dec=True)))
        if streak:
            out.append(("P: decides a pending shadow decision otherwise (streak breaks)", st(streak=False)))
        if ppc == "start":
            if split_check:
                out.append(("P: check1 (disagree written, breaker trips)", st(tripped=True, ppc="check2")))
            else:
                out.append(("P: check (one lock: rule held, then the disagreement written)", st(tripped=True, hold_rule=True, ppc="done")))
                out.append(("P: check crashes after the hold, before the ledger", st(hold_rule=True, ppc="crashed")))
        elif ppc == "check2":
            out.append(("P: check2 hold rule:<id>", st(hold_rule=True, ppc="done")))
            out.append(("P: crashes before check2", st(ppc="crashed")))
        for k, p in enumerate(PROCS):
            pc = pcs[k]

            def go(new_pc, ready=None, **kw):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                rd2 = rd[:k] + ((ready if ready is not None else rd[k]),) + rd[k + 1:]
                return st(pcs=pcs2, rd=rd2, **kw)

            if pc == "consider":
                if hold_dec or hold_rule:
                    out.append((f"{p}: consider: held -> person", go("done", "person")))
                elif not streak:
                    out.append((f"{p}: consider: streak short -> shadow", go("record", "shadow")))
                elif live >= DAILY:
                    out.append((f"{p}: consider: daily reached -> person", go("done", "person")))
                else:
                    out.append((f"{p}: consider: Ready live", go("keys", "live")))
            elif pc == "keys":
                out.append((f"{p}: keys turn", go("record")))
            elif pc == "record":
                if rd[k] == "shadow":
                    out.append((f"{p}: record shadow row", go("done", "shadow")))
                    continue
                held = hold_dec or hold_rule
                if recheck_hold and held:
                    out.append((f"{p}: record: held -> person", go("done", "person")))
                elif recheck_streak and not streak:
                    out.append((f"{p}: record: streak short -> shadow row", go("done", "shadow")))
                elif live >= DAILY:
                    out.append((f"{p}: record: daily reached -> person", go("done", "person")))
                else:
                    why = ""
                    if held:
                        why = "H: a live row appended under a hold"
                    elif tripped:
                        why = "B: a live row appended after the breaker tripped"
                    elif not streak:
                        why = "S: a live row appended with the agreement streak short"
                    out.append((f"{p}: record: live row appended", go("effect", "Live", live=live + 1, bad=why)))
            elif pc == "effect":
                out.append((f"{p}: effect", go("done", "acted" if rd[k] == "Live" else "BAD-effect")))
        return out

    def invariant(s):
        hold_dec, hold_rule, tripped, streak, live, ppc, pcs, rd, bad = s
        if bad:
            return bad
        if live > DAILY:
            return f"D: {live} live rows, daily is {DAILY}"
        if "BAD-effect" in rd:
            return "E: an effect without a Live outcome"
        quiet = all(pc == "done" for pc in pcs) and ppc in ("done", "crashed")
        if quiet and tripped and not hold_rule:
            return "B': everything stopped, the breaker tripped, and the rule is not held: it decides live on"
        return None

    return init, actions, invariant


def failures(split=False, tick=True):
    """failures_in_a_row: a run fails (the count reaches the limit), then a later run succeeds.
    T decides live after; invariant B and B' as above."""
    # state: (count, tripped, hold_rule, f_pc, ok_pc, t_pc, bad)
    init = (0, False, False, "start", "start", "consider" if tick else "done", "")

    def actions(s):
        count, tripped, held, fpc, opc, tpc, bad = s
        if bad:
            return []
        out = []
        if fpc == "start":
            if split:
                out.append(("F: fail1 (count 1 = limit, written)", (1, True, held, "fail2", opc, tpc, bad)))
            else:
                out.append(("F: fail (one lock: hold, then the count)", (1, True, True, "done", opc, tpc, bad)))
                out.append(("F: crashes after the hold, before the count", (0, False, True, "crashed", opc, tpc, bad)))
        elif fpc == "fail2":
            out.append(("F: fail2 hold rule:<id>", (count, tripped, True, "done", opc, tpc, bad)))
            out.append(("F: crashes before fail2", (count, tripped, held, "crashed", opc, tpc, bad)))
        if opc == "start" and fpc != "start":
            out.append(("O: a later run succeeds (count reset to 0)", (0, tripped, held, fpc, "done", tpc, bad)))
        if tpc == "consider":
            out.append(("T: consider" + (": held" if held else ": Ready live"), (count, tripped, held, fpc, opc, "done" if held else "record", bad)))
        elif tpc == "record":
            why = "B: a live row appended after the breaker tripped" if (tripped and not held) else ""
            out.append(("T: record" + (": held" if held else ": live row"), (count, tripped, held, fpc, opc, "done", why)))
        return out

    def invariant(s):
        count, tripped, held, fpc, opc, tpc, bad = s
        if bad:
            return bad
        if fpc in ("done", "crashed") and opc == "done" and tpc == "done" and tripped and not held:
            return "B': everything stopped, the failures breaker tripped, and the rule is not held"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A1 holds, breakers and the shadow->live gate against two ticks deciding at once")
    ok &= not report("before the fix: the breaker holds in a second lock (expect B or B')", check(*model(split_check=True, recheck_streak=False)))
    ok &= not report("before the fix: the streak is read only in consider (expect S)", check(*model(split_check=False, recheck_streak=False)))
    ok &= not report("mutation: record does not check holds again (expect H)", check(*model(recheck_hold=False)))
    ok &= report("as fixed: H, B, B', S, D, E", check(*model()))
    ok &= not report("failures breaker before the fix (expect B or B')", check(*failures(split=True)))
    ok &= not report("failures breaker before the fix, no tick (expect B': a crash loses the trip)", check(*failures(split=True, tick=False)))
    ok &= report("failures breaker as fixed: B, B'", check(*failures(split=False)))
    sys.exit(0 if ok else 1)
