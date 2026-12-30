"""Generate shortest prefixes and every next operation for the Rust integration test.

Code: src/work.rs, src/queue.rs, src/autonomy/holds.rs, tests/formal_models.rs
Property: every reachable state has an explicit outcome for each operation, including refusals. A cooperative actor can finish or recover.
Result: checked by finite closure and reverse reachability. Rust replays the same edges against temporary stores.
"""
from collections import deque
import json
import sys
from pathlib import Path


def work(s, op):
    if s == "open" and op == "deliver":
        return "pending"
    if s in ("pending", "passed"):
        if op == "pass":
            return "passed"
        if op == "fail":
            return "pending"
        if op == "accept" and s == "passed":
            return "accepted"
        if op == "reject":
            return "rejected"
        if op == "rework":
            return "open"
    if s == "accepted" and op == "retract":
        return "passed"


HANDOFF = "agent_failed foreign empty_answer escalate no_verdict"


def queue(s, op):
    if s in ("closed", "answered"):
        return None
    if op == "close":
        return "closed"
    if op == "human":
        return "answered"
    if s == "idle" and op == "claim":
        return "in_progress"
    if s == "in_progress":
        if op in HANDOFF.split():
            return op
        return {"preflight": "idle", "shadow": "shadow", "evaluate": "evaluated",
                "changed": "authority_changed"}.get(op)
    if s == "evaluated":
        return {"error": "policy_error", "deny": "policy_changed"}.get(op)


def hold(s, op):
    if s == "clear" and op == "hold":
        return "held"
    if s == "held" and op == "lift":
        return "clear"


MACHINES = {
    "work": ("open", work, "deliver pass fail accept reject rework retract", {"accepted", "rejected"}),
    "queue": ("idle", queue, "claim preflight shadow evaluate changed error deny human close " + HANDOFF, {"answered", "closed"}),
    "hold": ("clear", hold, "hold lift", {"clear"}),
}


def cases(name):
    initial, transition, alphabet, goals = MACHINES[name]
    paths = {initial: []}
    todo = deque([initial])
    edges = []
    while todo:
        state = todo.popleft()
        for op in alphabet.split():
            target = transition(state, op)
            edges.append([paths[state], state, op, target])
            if target is not None and target not in paths:
                paths[target] = paths[state] + [op]
                todo.append(target)
    # Reject accidental coverage loss, including a deleted action or a now
    # unreachable intermediate state. Keep the published denominators current.
    assert len(set(alphabet.split())) == len(alphabet.split())
    valid = sum(t is not None for _, _, _, t in edges)
    counts = len(paths), len(alphabet.split()), valid, len(edges) - valid
    table = Path(__file__).resolve().parents[1] / "transition-coverage.md"
    rows = [row for row in table.read_text(encoding="utf-8").splitlines() if row.startswith(f"| `{name}` ")]
    assert len(rows) == 1 and tuple(map(int, rows[0].split("|")[2:-1])) == counts, (name, counts)
    can_finish = goals.copy()
    for _ in paths:
        can_finish.update(s for _, s, _, t in edges if t in can_finish)
    assert can_finish == set(paths), (name, paths.keys() - can_finish)
    return edges


if __name__ == "__main__":
    data = {name: cases(name) for name in MACHINES}
    if sys.argv[1:] == ["--vectors"]:
        print(json.dumps(data))
    else:
        for name, edges in data.items():
            valid = sum(t is not None for _, _, _, t in edges)
            print(name, len({e[1] for e in edges}), "states", valid, "allowed", len(edges)-valid, "refused")
