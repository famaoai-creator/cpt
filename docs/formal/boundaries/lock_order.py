"""Blocking file-lock orders across Work, Queue, handoff, Store and session recording.

Code: src/work.rs, src/work/transfer.rs, src/queue.rs, src/handoff.rs, src/life.rs, src/store/sqlite/delivery.rs
Property: selected nested blocking acquisitions have no circular wait. Two operations taking the same resource cannot both own it.
Result: check the full order graph and all two-client interleavings. Only simultaneous holds count. Nonblocking tries, SQL internals, callback locks and OS fairness are outside this projection.
"""
from collections import defaultdict
from itertools import combinations_with_replacement
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from _progress import verify

# Each path is a stack at its deepest point. Queue releases its lock before
# calling decide. Handoff releases acceptance before asking for approval.
STACKS = {
    "queue_claim": ("queue",),
    "queue_work": ("acceptance", "autonomy"),
    "rule_verdict": ("acceptance", "autonomy", "audit"),
    "publish": ("acceptance", "label", "audit"),
    "handoff_capture": ("transfer", "acceptance", "disclosure"),
    "handoff_link": ("transfer", "acceptance", "work_id", "audit"),
    "session_start": ("admission", "audit"),
    "session_end": ("disclosure", "audit"),
    "store_flush": ("delivery", "audit"),
}


def acyclic(stacks):
    graph = defaultdict(set)
    for stack in stacks:
        for i, lock in enumerate(stack):
            graph[lock].update(stack[i+1:])
    while graph:
        leaves = {k for k, v in graph.items() if not v}
        if not leaves:
            return False
        for leaf in leaves:
            del graph[leaf]
        for waiting in graph.values():
            waiting.difference_update(leaves)
    return True


def pair(a, b):
    stacks = (a, b)

    def held(i, pc):
        n = len(stacks[i])
        return stacks[i][:min(pc, 2*n-pc)]

    def steps(s):
        for i, stack in enumerate(stacks):
            pc = s[i]
            if pc == len(stack)*2:
                continue
            if pc < len(stack) and stack[pc] in held(1-i, s[1-i]):
                continue
            yield str(i), s[:i]+(pc+1,)+s[i+1:]

    def invariant(s):
        if set(held(0, s[0])).intersection(held(1, s[1])):
            return "shared ownership"

    final = (len(a)*2, len(b)*2)
    return verify((0, 0), steps, invariant, lambda s: s == final, lambda s, e: True)


if __name__ == "__main__":
    stacks = list(STACKS.values())
    assert acyclic(stacks)
    pairs = list(combinations_with_replacement(stacks, 2))
    print(len(pairs), "pairs", sum(pair(a, b)[0] for a, b in pairs), "states")
    for stack in stacks:
        assert not acyclic(stacks + [(stack[0], stack[0])])
        if len(stack) > 1:
            reverse = stack[::-1]
            assert not acyclic(stacks + [reverse])
            try:
                pair(stack, reverse)
            except AssertionError as err:
                assert err.args[0][0] == "recovery stalled"
            else:
                raise AssertionError(("missed inversion", stack))
