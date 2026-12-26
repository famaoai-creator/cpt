"""Notification judgment (projects/notify): hold silences, one fact is not
notified twice without the renotify conditions.

Code: projects/notify/src/judge.rs `judge`, with the ledger state it reads
  (FactState: last notified time, notify count) and the policy limits
  (renotify_max, renotify_interval_hours)
Property: P1 a candidate under a hold is never notified (or batched);
  P2 the same fact is notified again only after the renotify interval and
  never past renotify_max; P3 a resolved reason is never notified
Result: holds in all 13897 reachable states. Variants that check the hold
  after urgency, that renotify on silence alone (no interval), or that
  ignore the count cap give counterexamples (see the run output).

The model is one fact over discrete hours. The environment may place and
lift a hold, resolve the reason, and advance time; each hour the judgment
runs once with a candidate that would otherwise notify (a stalled loop at
local noon, under the daily limit). The ledger records a notification
exactly when the verdict is notify.

Limits: quiet hours, the daily limit and per-kind policy rules only turn
notify into batch or silent, so they cannot break P1-P3 and are not
modeled; batching itself is not modeled.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

MAX = 2        # renotify_max
INTERVAL = 24  # renotify_interval_hours
HORIZON = 72   # hours modeled


def judge(held, resolved, count, last, now, hold_last=False, no_interval=False, no_cap=False):
    """The rule order of judge.rs, for a candidate that wants to notify."""
    urgent = True
    if not hold_last and held:
        return "silent"
    if resolved:
        return "silent"
    if not no_cap and last is not None and count >= max(MAX, 1):
        return "silent"
    if not no_interval and last is not None and now < last + INTERVAL:
        return "silent"
    if hold_last and held and not urgent:
        return "silent"
    return "notify"


def model(**bad):
    # state: (hour, held, resolved, count, last_notified_hour or -1, violation or "")
    init = (0, False, False, 0, -1, "")

    def actions(s):
        hour, held, resolved, count, last, violation = s
        if violation or hour >= HORIZON:
            return []
        out = []
        for held2 in (held, not held):
            for resolved2 in (resolved, True):
                verdict = judge(held2, resolved2, count, None if last < 0 else last, hour, **bad)
                v = violation
                if verdict == "notify":
                    if held2:
                        v = "P1: notified under a hold"
                    elif resolved2:
                        v = "P3: notified after the reason resolved"
                    elif count >= MAX:
                        v = "P2: notified past renotify_max"
                    elif last >= 0 and hour < last + INTERVAL:
                        v = "P2: renotified inside the interval"
                count2 = count + (1 if verdict == "notify" else 0)
                last2 = hour if verdict == "notify" else last
                out.append((f"h{hour} held={held2} resolved={resolved2} -> {verdict}",
                            (hour + 1, held2, resolved2, count2, last2, v)))
        return out

    def invariant(s):
        return s[5] or None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = report("notify judgment as implemented", model())
    for name, bad in [
        ("broken: hold checked after urgency", {"hold_last": True}),
        ("broken: renotify on silence alone", {"no_interval": True}),
        ("broken: no count cap", {"no_cap": True}),
    ]:
        states, counterexample = model(**bad)
        print(f"  {'FAIL' if counterexample else 'OK  '} {name}: "
              f"{'counterexample ' + str(counterexample[1][-1]) if counterexample else 'no counterexample'}"
              f" ({states} states)")
        ok = ok and counterexample is not None
    sys.exit(0 if ok else 1)
