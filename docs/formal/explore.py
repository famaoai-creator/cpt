"""A small explicit-state model checker (like TLC): breadth-first over every interleaving,
checking an invariant in each reachable state; on a violation, the shortest trace to it."""
from collections import deque


def check(init, actions, invariant, limit=2_000_000):
    """init: a hashable state; actions(s) -> [(label, s2)]; invariant(s) -> None or why.
    Returns (states_seen, None) or (states_seen, (why, [labels...]))."""
    parent = {init: None}
    queue = deque([init])
    while queue:
        s = queue.popleft()
        why = invariant(s)
        if why:
            trace = []
            while parent[s] is not None:
                s, label = parent[s]
                trace.append(label)
            return len(parent), (why, trace[::-1])
        for label, t in actions(s):
            if t not in parent:
                parent[t] = (s, label)
                queue.append(t)
                if len(parent) > limit:
                    raise RuntimeError("state space over the limit")
    return len(parent), None


def report(name, result):
    seen, bad = result
    if bad is None:
        print(f"  OK   {name}: invariant holds in all {seen} reachable states")
        return True
    why, trace = bad
    print(f"  FAIL {name}: {why} (after {len(trace)} steps, {seen} states searched)")
    for i, step in enumerate(trace, 1):
        print(f"         {i:2}. {step}")
    return False
