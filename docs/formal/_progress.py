"""Finite interleavings with shortest safety witnesses and conditional termination."""


def verify(initial, actions, invariant, finished, recover):
    # Explore arbitrary external interference. Then freeze new requests/faults
    # and require every path using the designated recovery steps to terminate.
    paths = {initial: ()}
    queue = [initial]
    successors = {}
    edges = 0
    labels = set()
    for state in queue:
        why = invariant(state)
        if why:
            raise AssertionError((why, paths[state], state))
        progress = set()
        for event, after in actions(state):
            labels.add(event)
            edges += 1
            if after not in paths:
                paths[after] = paths[state] + (event,)
                queue.append(after)
            if recover(state, event):
                progress.add(after)
        if not finished(state):
            successors[state] = progress
    # Universal predecessor, excluding dead ends. A residual cycle is a
    # possible livelock, even if an alternative branch reaches a goal.
    rounds = 0
    while successors:
        removable = [s for s, out in successors.items() if out and out.isdisjoint(successors)]
        if not removable:
            s = min(successors, key=lambda k: len(paths[k]))
            raise AssertionError(("recovery stalled", paths[s], s))
        for s in removable:
            del successors[s]
        rounds += 1
    return len(paths), edges, rounds, labels


def counterexample(run, variant, reason):
    try:
        run(variant)
    except AssertionError as exc:
        if exc.args[0][0] == reason:
            return
        raise
    raise AssertionError(("undetected mutation", variant))
