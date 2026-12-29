"""Delegation paths for a future multi-hop scheduler and today's disclosure boundaries.

Code: src/mcp/external/delegate.rs finish_delegate, src/life.rs share_as, projects/console/src/panels/answer_metrics/checks.rs independent
Property: assignments convey no rights. Each step independently checks authority, preserves all owners, rejects cycles and excludes every participant from grading.
Result: finite design check for three workers. Role and run separation do not prove independent human or model identity. The path and cycle rules are proposed constraints, not a deployed delegation protocol.
"""
from itertools import product


def evaluate(omit=None):
    count = 0
    # Worker 0 starts the path. Two further requests may return to any worker.
    # Bits denote read and disclose permissions and, separately, two origins.
    for second, third in product(range(3), repeat=2):
        path = (0, second, third)
        if omit != "cycle" and len(set(path)) != 3:
            continue
        if len(set(path)) < 3:
            return "cycle"
        for rights in product(range(4), repeat=3):
            effective = rights[0]
            for i in path[1:]:
                effective = rights[i] if omit == "scope" else effective & rights[i]
            for origin, extra, destination in product(range(4), repeat=3):
                carried = extra if omit == "origin" else origin | extra
                for live, filtered in product((False, True), repeat=2):
                    count += 1
                    disclose = ((live or omit == "live") and (not filtered or omit == "filter")
                                and effective == 3 and not (carried & ~destination))
                    authorized = (all(r == 3 for r in rights) and live and not filtered
                                  and origin & destination == origin and extra & destination == extra)
                    if disclose != authorized:
                        return "disclosure"
    for reviewer in range(4):
        if (reviewer != 2 if omit == "independent" else reviewer not in (0, 1, 2)) != (reviewer == 3):
            return "self review"
    return count


if __name__ == "__main__":
    n = evaluate()
    assert isinstance(n, int) and n > 0
    for guard in ("scope", "origin", "live", "filter"):
        assert evaluate(guard) == "disclosure", guard
    assert evaluate("cycle") == "cycle"
    assert evaluate("independent") == "self review"
    print(n, "acyclic disclosure cases")
