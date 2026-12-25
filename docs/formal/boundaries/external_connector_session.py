"""A scoped connector reference can authorize at most one dispatch per request.

Code: src/mcp/external/connectors.rs connector, src/act.rs decide_request and request_via
Property: A changed or expired lease cannot dispatch, a deferred write cannot
  reach a different process, and lost or withheld answers never trigger replay.
  A rule's decision is recorded only for a write that is dispatched. A request
  refused before dispatch keeps the lease; a dispatched one keeps it only when
  its answer came and was disclosed. A lease invalidated during dispatch
  permits neither answer nor error disclosure.
Result: All combinations pass. Reusing the original authorization, queuing a
  deferred reference, forwarding errors separately, retrying a lost call,
  recording a shadow decision for a refused write, dropping the lease on a
  refusal, disclosing after invalidation or keeping a lost session fails.

One observed reference and one attempted action. Changes are visible at the
next check. An already dispatched action can finish after a policy change.
"""
from itertools import product


def run(flags, mutation):
    same, grant, config, time, allowed, held, live, reply, destination, safe, still_valid = flags
    valid = same and (mutation == "cached" or (grant and config and time and allowed and not held))
    pending = valid and not live and mutation == "queue"
    calls = int(valid and live)
    fields = set()
    if calls:
        if not reply:
            if mutation == "retry":
                calls += 1
        elif destination and safe and (still_valid or mutation == "late"):
            fields.update(("answer", "error"))
        elif mutation == "error":
            fields.add("error")
    # A rule in the shadow would record what it would decide for a write that is not made.
    recorded = calls or int(valid and not live and mutation == "shadow")
    # The lease after the request: untouched when nothing was sent, else by the answer.
    if calls:
        kept = bool(fields) or mutation == "keep"
    else:
        kept = valid and mutation != "drop"
    # Expire the lease, then consider a worker draining its pending queue.
    return calls, int(pending), fields, recorded, kept


def holds(flags, result):
    calls, later, fields, recorded, kept = result
    usable = all(flags[:5]) and not flags[5]
    authorized = usable and flags[6]
    disclosed = authorized and all(flags[7:])
    return (calls == int(authorized) and not later and bool(fields) == disclosed
            and recorded == calls and kept == (disclosed or (usable and not authorized)))


def check():
    mutations = {"cached", "queue", "retry", "error", "shadow", "drop", "keep", "late"}
    caught = set()
    for flags in product((False, True), repeat=11):
        assert holds(flags, run(flags, None))
        caught.update(m for m in mutations if not holds(flags, run(flags, m)))
    assert caught == mutations


if __name__ == "__main__":
    check()
