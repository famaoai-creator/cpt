"""A scoped connector reference can authorize at most one dispatch per request.

Code: src/mcp/external/connectors.rs connector, src/act.rs decide_request and request_via
Property: A changed or expired lease cannot dispatch, a deferred write cannot
  reach a different process, and lost or withheld answers never trigger replay.
Result: All combinations pass. Reusing the original authorization, queuing a
  deferred reference, forwarding errors separately or retrying a lost call fails.

One observed reference and one attempted action. Changes are visible at the
next check. An already dispatched action can finish after a policy change.
"""
from itertools import product


def run(flags, mutation):
    same, grant, config, time, allowed, held, live, reply, destination, safe = flags
    valid = same and (mutation == "cached" or (grant and config and time and allowed and not held))
    pending = valid and not live and mutation == "queue"
    calls = int(valid and live)
    fields = set()
    if calls:
        if not reply:
            if mutation == "retry":
                calls += 1
        elif destination and safe:
            fields.update(("answer", "error"))
        elif mutation == "error":
            fields.add("error")
    # Expire the lease, then consider a worker draining its pending queue.
    return calls, int(pending), fields


def holds(flags, result):
    calls, later, fields = result
    authorized = all(flags[:5]) and not flags[5] and flags[6]
    return (calls == int(authorized) and not later
            and bool(fields) == (authorized and all(flags[7:])))


def check():
    mutations = {"cached", "queue", "retry", "error"}
    caught = set()
    for flags in product((False, True), repeat=10):
        assert holds(flags, run(flags, None))
        caught.update(m for m in mutations if not holds(flags, run(flags, m)))
    assert caught == mutations


if __name__ == "__main__":
    check()
