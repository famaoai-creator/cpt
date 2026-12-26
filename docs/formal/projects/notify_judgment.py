"""Notification judgment (projects/notify): hold silences, one fact is not
notified twice without the renotify conditions, also when two ticks run at once;
the outlet hands nothing egress refuses, and never hands one delivery twice.

Code: projects/notify/src/judge.rs `judge`, with the ledger state it reads
  (FactState: last notified time, notify count) and the policy limits
  (renotify_max, renotify_interval_hours); projects/notify/src/round.rs `run`
  and ledger.rs `reserve`, `record` for ticks that overlap or stop half way;
  projects/notify/src/outlet.rs `process` and ledger.rs `claim_many`, `advance`
  for the outlet
Property: P1 a candidate under a hold is never notified (or batched);
  P2 the same fact is notified again only after the renotify interval and
  never past renotify_max; P3 a resolved reason is never notified;
  P4 with two ticks at once, each fact is notified at most once in the
  interval and its count says so, and no more notifications than the daily
  limit are recorded; P5 a tick run alone after others stopped anywhere finds
  the places they took for its own facts, and does not lose them;
  P6 what egress refuses is never composed, and one delivery is composed at
  most once, also when a tick stops or outlives its claim
Result: holds in all 13897 reachable states. Variants that check the hold
  after urgency, that renotify on silence alone (no interval), or that
  ignore the count cap give counterexamples (see the run output). For
  overlapping ticks, variants that write a fact without comparing its rev,
  that count the day's notifications and then write, or that take a new place
  on every try give counterexamples too. The outlet holds in all 258 states;
  handing without a claim, without the egress gate, or again after an expired
  claim gives counterexamples.

The first model is one fact over discrete hours. The environment may place and
lift a hold, resolve the reason, and advance time; each hour the judgment
runs once with a candidate that would otherwise notify (a stalled loop at
local noon, under the daily limit). The ledger records a notification
exactly when the verdict is notify.

The second model is two ticks within one interval over two facts, in one
compartment each, with one or two places a day. A tick reads the facts and
the places taken, judges each fact and takes its place (one transaction in
the operator's scope), then records each compartment (one transaction), and
judges again when the fact changed. It may stop between any two steps.

The third model is two ticks handing two deliveries at the outlet, one of
which egress refuses. Each tick claims a queued delivery (one transaction,
spending an attempt), asks cpt, and records the answer. It may stop between
any two steps, also after the envelope exists. A claim may expire while its
tick still runs; the delivery is then unknown and is never handed again.

Limits: urgent notifications take no place and are not in the second model;
nor is a ledger without the operator's scope, where overlapping ticks may
exceed the daily limit (README). Quiet hours, the daily limit and per-kind policy rules only turn
notify into batch or silent, so they cannot break P1-P3 and are not
modeled; batching itself is not modeled. The outlet model covers the claim
protocol and the egress gate, not cpt's own delivery (at most once, guarded
by the send decision), nor the counts a failed or digested delivery gives
back or adds (tests in projects/notify/tests/notify_tests.rs).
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


FACTS = (0, 1)
# What is urgent moves between two ticks, so they need not judge in one order.
ORDER = ((0, 1), (1, 0))


def overlap(limit, no_rev=False, count_then_write=False, new_place=False):
    """Two ticks, each: read -> take a place per fact -> record per fact."""
    # facts: (rev, count) each; places: a set of ids; ticks: (step, seen facts,
    # seen places, verdicts); told: how often each fact was recorded notified.
    start = ("read", None, None, (None, None))
    init = (((0, 0), (0, 0)), frozenset(), (start, start), (0, 0))

    def put(t, i, v):
        return t[:i] + (v,) + t[i + 1:]

    def place(who, fact, count):
        return (fact, count, who) if new_place else (fact, count)

    def actions(s):
        facts, places, ticks, told = s
        out = []
        for who, (step, seen, seen_places, verdicts) in enumerate(ticks):
            if step == "end":
                continue
            out.append((f"tick {who} stops", (facts, places, put(ticks, who, ("end", None, None, (None, None))), told)))
            if step == "read":
                out.append((f"tick {who} reads", (facts, places, put(ticks, who, (("take", 0), facts, places, verdicts)), told)))
                continue
            what, i = step
            following = (what, i + 1) if i + 1 < len(FACTS) else (("record", 0) if what == "take" else "end")
            f = ORDER[who][i]
            if what == "take":
                verdict, places2, seen_places2 = "silent", places, seen_places
                if seen[f][1] == 0:  # not notified in this interval yet
                    mine = place(who, f, 0)
                    now = seen_places if count_then_write else places
                    if len(now - {mine}) < limit:
                        verdict, places2, seen_places2 = "notify", places | {mine}, seen_places | {mine}
                t2 = (following, seen, seen_places2, put(verdicts, f, verdict))
                out.append((f"tick {who} judges {f}: {verdict}", (facts, places2, put(ticks, who, t2), told)))
            elif facts[f][0] == seen[f][0] or no_rev:
                notify = verdicts[f] == "notify"
                facts2 = put(facts, f, (facts[f][0] + 1, seen[f][1] + notify))
                t2 = (following, seen, seen_places, verdicts)
                out.append((f"tick {who} records {f}: {verdicts[f]}",
                            (facts2, places, put(ticks, who, t2), put(told, f, told[f] + notify))))
            else:
                # Changed meanwhile: judge it again from what is there.
                verdict, places2 = "silent", places
                if facts[f][1] == 0 and len(places - {place(who, f, 0)}) < limit:
                    verdict, places2 = "notify", places | {place(who, f, 0)}
                t2 = (step, put(seen, f, facts[f]), seen_places, put(verdicts, f, verdict))
                out.append((f"tick {who} judges {f} again: {verdict}", (facts, places2, put(ticks, who, t2), told)))
        return out

    def invariant(s):
        facts, places, ticks, told = s
        for f in FACTS:
            if told[f] > 1:
                return f"P4: fact {f} notified twice"
            if told[f] != facts[f][1]:
                return f"P4: fact {f} notified {told[f]} times, its count says {facts[f][1]}"
        if sum(told) > limit:
            return "P4: more notifications than the daily limit"
        if all(t[0] == "end" for t in ticks):
            # A place without its notification is held only by that fact, for its next tick.
            for f in FACTS:
                others = {p for p in places if p[:2] != (f, 0)} | {p for p in places if len(p) > 2}
                if told[f] == 0 and any(p[0] == f for p in places) and len(others) >= limit:
                    return f"P5: fact {f} lost the place taken for it"
        return None

    return check(init, actions, invariant)


def outlet(no_claim=False, no_egress=False, resend=False):
    """Two ticks handing two deliveries: claim (one transaction), ask cpt,
    record. Delivery 0 may go out, delivery 1 is refused by egress. `resend`
    is the first version, which queued an expired claim again."""
    # deliveries: (state, attempts) each; ticks: (step, holding) each;
    # composed: envelopes per delivery
    def put(t, i, v):
        return t[:i] + (v,) + t[i + 1:]

    init = ((("queued", 0), ("queued", 0)), (("claim", None), ("claim", None)), (0, 0), "")
    egress_ok = (True, False)

    def actions(s):
        deliveries, ticks, composed, violation = s
        if violation:
            return []
        out = []
        for who, (step, i) in enumerate(ticks):
            idle = put(ticks, who, ("claim", None))
            if step != "claim":
                out.append((f"tick {who} stops", (deliveries, idle, composed, violation)))
            if step == "claim":
                for j in FACTS:
                    if (deliveries[j][0] == "queued" and deliveries[j][1] < 2) or (no_claim and deliveries[j][1] < 2):
                        d2 = put(deliveries, j, ("composing", deliveries[j][1] + 1))
                        out.append((f"tick {who} claims {j}", (d2, put(ticks, who, ("ask", j)), composed, violation)))
            elif step == "ask":
                if egress_ok[i] or no_egress:
                    v = violation
                    if not egress_ok[i]:
                        v = "P6: composed what egress refuses"
                    elif composed[i] >= 1:
                        v = "P6: one delivery composed twice"
                    out.append((f"cpt composes {i} for tick {who}",
                                (deliveries, put(ticks, who, ("composed", i)), put(composed, i, composed[i] + 1), v)))
                else:
                    out.append((f"cpt refuses {i} for tick {who}", (deliveries, put(ticks, who, ("refused", i)), composed, violation)))
            else:  # record the answer
                state, tried = deliveries[i]
                if step == "composed" and state in ("composing", "unknown"):
                    d2 = put(deliveries, i, ("waiting", tried))
                elif step == "refused" and state == "composing":
                    d2 = put(deliveries, i, ("failed" if tried >= 2 else "queued", tried))
                else:
                    d2 = deliveries
                out.append((f"tick {who} records {step} {i}", (d2, idle, composed, violation)))
        for i in FACTS:
            if deliveries[i][0] == "composing":
                d2 = put(deliveries, i, ("queued" if resend else "unknown", deliveries[i][1]))
                out.append((f"the claim on {i} expires", (d2, ticks, composed, violation)))
        return out

    def invariant(s):
        return s[3] or None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = report("notify judgment as implemented", model())
    ok = report("outlet handing as implemented", outlet()) and ok
    for limit in (1, 2):
        ok = report(f"overlapping ticks, {limit} a day", overlap(limit)) and ok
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
    for name, limit, bad in [
        ("broken: a fact written without its rev", 2, {"no_rev": True}),
        ("broken: places counted, then written", 1, {"count_then_write": True}),
        ("broken: a new place on every try", 1, {"new_place": True}),
    ]:
        states, counterexample = overlap(limit, **bad)
        print(f"  {'FAIL' if counterexample else 'OK  '} {name}: "
              f"{'counterexample ' + str(counterexample[1][-1]) if counterexample else 'no counterexample'}"
              f" ({states} states)")
        ok = ok and counterexample is not None
    for name, bad in [
        ("broken: handing without a claim", {"no_claim": True}),
        ("broken: composing without the egress gate", {"no_egress": True}),
        ("broken: an expired claim is handed again", {"resend": True}),
    ]:
        states, counterexample = outlet(**bad)
        print(f"  {'FAIL' if counterexample else 'OK  '} {name}: "
              f"{'counterexample ' + str(counterexample[1][-1]) if counterexample else 'no counterexample'}"
              f" ({states} states)")
        ok = ok and counterexample is not None
    sys.exit(0 if ok else 1)
