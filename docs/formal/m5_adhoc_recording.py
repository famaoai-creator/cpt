"""M5: ad hoc recordings (src/capture.rs start_adhoc / run, find_grant, Session::segment / stop, src/cli/decide.rs adhoc_start).

A meeting no calendar scheduled and no grant names is started now, `cpt capture-audio start
<event> [--minutes M]`, and each segment is `cpt capture-audio capture <event>` (a tick).

Processes and the person, interleaved at every step, over a clock t = 0..T:
  P  the person starts event a:   lock -> check -> decide (the person) -> append -> unlock
  R  a program starts event b:    lock -> check -> decide (a live record rule with
                                   adhoc_minutes, not held, daily) -> append -> unlock
  C  a calendar meeting c starts (its record rule):  lock -> check (no ad hoc recording runs)
                                   -> decide -> append -> unlock (src/capture.rs starts_lock)
     check (under the lock): the person's ad hoc grant stands (media.toml adhoc_minutes),
     the event was not started before, no other recording runs now (from <= t < until, not
     stopped); minutes <= the grant's.
  tick  opens a segment of a started event at t: from <= t < until, not stopped, the
     person's grant still stands, and for a rule's recording the rule is live and not held.
     A segment is open until time passes or the recording is ended (done closes it).
  person  holds decision:record, withdraws the ad hoc grant, ends a recording (done),
     or time passes.

Invariants:
  I1 one recording at a time: at most one segment is open
  I2 a segment lies in its start's [from, until), before any stop, while the grant stood
  I3 a rule's segment never while the rule is held
  I4 a start is the person's, or a live rule's not held, within daily; until - from <= grant
  I5 one start per event
Known bad: `old_lock` (check and append not under one lock: two starts at once both pass
the check, two recordings run), `old_segment` (a segment checks only its span),
`old_calendar` (the calendar meeting's start without the lock the ad hoc starts take).
"""
import sys
from explore import check, report

T = 3          # the clock: 0..T
GRANT = 2      # media.toml adhoc_minutes, in ticks
RULE_MAX = 1   # the rule's adhoc_minutes
DAILY = 1
PROCS = (("P", "a", "person", GRANT), ("R", "b", "rule", RULE_MAX), ("C", "c", "calendar", 1))


def model(old_lock=False, old_segment=False, old_calendar=False):
    # state: (t, held, grant, lock, starts, stopped, segments, pcs, rule_live_today, open)
    #   starts: tuple of (event, from, until, by)   segments: tuple of (event, t, by, held, grant, stopped)
    #   open: the events whose segment records now
    init = (0, False, True, None, (), (), (), tuple("lock" for _ in PROCS), 0, ())

    def started(starts, e):
        return next((s for s in starts if s[0] == e), None)

    def runs(starts, stopped, t, other):
        return any(s[0] != other and s[1] <= t < s[2] and s[0] not in stopped for s in starts)

    def actions(s):
        t, held, grant, lock, starts, stopped, segs, pcs, live_today, opened = s
        out = []
        if t < T:
            out.append(("time passes", (t + 1,) + s[1:-1] + ((),)))
        if not held:
            out.append(("person: cpt hold decision:record", (t, True) + s[2:]))
        if grant:
            out.append(("person: withdraws adhoc_minutes", (t, held, False) + s[3:]))
        for st in starts:
            if st[0] not in stopped:
                rest = tuple(x for x in opened if x != st[0])
                out.append((f"person: done {st[0]}", (t, held, grant, lock, starts, stopped + (st[0],), segs, pcs, live_today, rest)))
        # the tick: a segment of each started event
        for (e, frm, until, by) in starts:
            ok = frm <= t < until
            if not old_segment:
                # a calendar meeting's segments follow its own grant (M2); here only its stop
                ok = ok and e not in stopped and (by == "calendar" or grant) and not (by == "rule" and held)
            if ok and not any(x[0] == e and x[1] == t for x in segs):
                seg = (e, t, by, held, grant, e in stopped)
                out.append((f"tick: segment of {e} at {t}", (t, held, grant, lock, starts, stopped, segs + (seg,), pcs, live_today, opened + (e,))))
        for k, (p, e, who, minutes) in enumerate(PROCS):
            pc = pcs[k]

            def go(new_pc, label, *, lock=lock, starts=starts, live_today=live_today):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                out.append((f"{p}({e}): {label}", (t, held, grant, lock, starts, stopped, segs, pcs2, live_today, opened)))

            if pc == "lock":
                if old_lock or (old_calendar and who == "calendar"):
                    go("check", "no lock")
                elif lock is None:
                    go("check", "lock", lock=p)
            elif pc == "check":
                if who == "calendar":
                    # the calendar path checks only that no ad hoc recording runs
                    adhoc = tuple(x for x in starts if x[3] != "calendar")
                    if started(starts, e) or runs(adhoc, stopped, t, e):
                        go("unlock", "check: refused")
                    else:
                        go("decide", "check: passes")
                elif not grant or started(starts, e) or runs(starts, stopped, t, e) or minutes > GRANT:
                    go("unlock", "check: refused")
                else:
                    go("decide", "check: passes")
            elif pc == "decide":
                if who in ("person", "calendar"):
                    go("append", "decide: the person (or the calendar's record rule, M2)")
                elif held or live_today >= DAILY or minutes > RULE_MAX:
                    go("unlock", "decide: the rule does not (held, daily, longer)")
                else:
                    go("append", "decide: the rule", live_today=live_today + 1)
            elif pc == "append":
                go("unlock", "append the start row", starts=starts + ((e, t, t + minutes, who),))
            elif pc == "unlock":
                go("done", "unlock", lock=None if lock == p else lock)
        return out

    return init, actions


def invariant(s):
    t, held, grant, lock, starts, stopped, segs, pcs, live_today, opened = s
    if len(opened) > 1:
        return f"I1: two recordings at once ({', '.join(opened)})"
    for (e, at, by, h, g, st) in segs:
        start = next((x for x in starts if x[0] == e), None)
        if start is None or not (start[1] <= at < start[2]) or st or (not g and by != "calendar"):
            return f"I2: segment of {e} at {at} outside its start, after a stop, or without the grant"
        if by == "rule" and h:
            return f"I3: a rule's segment of {e} while held"
    for (e, frm, until, by) in starts:
        if by != "calendar" and until - frm > GRANT:
            return f"I4: {e} longer than the person's grant"
    if live_today > DAILY:
        return "I4: more rule starts than daily"
    events = [x[0] for x in starts]
    if len(events) != len(set(events)):
        return "I5: two starts of one event"
    return None


if __name__ == "__main__":
    print("M5 ad hoc recordings: started now, one at a time, inside the person's grant")
    ok = report("as the code is", check(*model(), invariant))
    bad_lock = check(*model(old_lock=True), invariant)
    bad_segment = check(*model(old_segment=True), invariant)
    bad_calendar = check(*model(old_calendar=True), invariant)
    print("  known bad (expect counterexamples):")
    ok &= not report("starts without one lock", bad_lock)
    ok &= not report("a segment that checks only its span", bad_segment)
    ok &= not report("a calendar meeting's start without the starts' lock", bad_calendar)
    sys.exit(0 if ok else 1)
