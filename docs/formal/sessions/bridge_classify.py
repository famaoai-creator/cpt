"""Every agent line the bridge passes to the connector was classified and decided.

Code: src/mcp_bridge.rs `from_agent` (http, sse and run_stdio relays), cpt_adapter::mcp::message
Property: whatever lines the agent writes, every tools/call the connector runs is one the
bridge read as a single JSON object (C1) and the policy allowed, for the tool the connector
runs (C2).
Result: holds in every reachable state with the classifier and the re-serialized value
forwarded. Before (a line parsed leniently, any line that is not a tools/call passed on raw),
a JSON-RPC batch with a forbidden call in it reaches the connector undecided (C1), and a line
with "params" twice, decided on the last, is run on the first by a connector that keeps the
first (C1, and C2). Re-serializing alone (no classifier) still passes the batch on (C1).
States: 10 reachable with the fix (LINES = 3); each counterexample is one line long.

The agent writes up to LINES lines, each one of: an allowed call, a forbidden call, a batch
holding a forbidden call, an object with "params" twice (first: forbidden, last: allowed), or
junk. The bridge takes each line and either answers it (refused, or the policy says no) or
passes something to the connector. The connector reads what it gets: a batch runs every call
in it; an object with a key twice is read keeping the first (a reader serde_json is not).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

LINES = 3
KINDS = ("allowed", "forbidden", "batch", "twice", "junk")


def bridge(kind, classify, reserialize):
    """What reaches the connector for one agent line, as (tool the connector runs,
    classified, decided allowed for that tool), or None when nothing is passed on."""
    if classify and kind in ("batch", "twice", "junk"):
        return None  # answered with a JSON-RPC error, id null
    # The bridge's own read: serde_json, the last of a key twice.
    if kind == "allowed":
        bridge_tool = "search"
    elif kind == "forbidden":
        bridge_tool = "send"
    elif kind == "twice":
        bridge_tool = "search"
    else:
        bridge_tool = None  # a batch or junk: not a tools/call, so not decided
    if bridge_tool == "send":
        return None  # the policy refuses
    decided = bridge_tool is not None
    # What the connector reads.
    if kind == "junk":
        return None  # the connector runs nothing
    if kind == "batch":
        runs = "send"
    elif kind == "twice":
        runs = "search" if reserialize else "send"
    else:
        runs = bridge_tool
    # Classified: read as one JSON object with distinct keys, which only these lines are.
    return (runs, kind in ("allowed", "forbidden"), decided and runs == bridge_tool)


def model(classify, reserialize, kinds=KINDS):
    init = (0, ())

    def actions(st):
        n, ran = st
        if n >= LINES:
            return []
        out = []
        for kind in kinds:
            got = bridge(kind, classify, reserialize)
            out.append((f"agent writes a {kind} line", (n + 1, ran + ((kind,) + got,) if got else ran)))
        return out

    def invariant(st):
        for kind, runs, classified, decided in st[1]:
            if not classified:
                return f"C1: the connector ran {runs} from a {kind} line the bridge never classified"
            if not decided:
                return f"C2: the connector ran {runs} from a {kind} line the policy did not allow for it"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C1 every line passed on was classified; C2 and decided for the tool the connector runs")
    ok &= not report("before: lenient parse, the raw line passed on (expect a counterexample)", check(*model(False, False)))
    ok &= not report("before, no batch written (expect the line with a key twice)", check(*model(False, False, ("allowed", "forbidden", "twice", "junk"))))
    ok &= not report("re-serialized only, no classifier (expect a counterexample)", check(*model(False, True)))
    ok &= report("from_agent: one JSON object or refused, the parsed value passed on", check(*model(True, True)))
    sys.exit(0 if ok else 1)
