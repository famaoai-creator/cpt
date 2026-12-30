"""Count the declared domains. Emit these only after the strict model job succeeds."""
from itertools import combinations_with_replacement
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "docs" / "formal"))
from boundaries import actor_paths, lock_order
from audit import store_restart
from work import recovery_boundaries, transition_replay
from sessions import grant_lifecycle
from work import answer_lifecycle
import transition_inventory


def metrics():
    inventory = transition_inventory.ROWS
    result = {"state_enums": len(inventory), "variants": sum(len(r[2].split()) for r in inventory)}
    for name in transition_replay.MACHINES:
        cases = transition_replay.cases(name)
        result[name + "_allowed"] = sum(t is not None for _, _, _, t in cases)
        result[name + "_refused_or_unchanged"] = sum(t is None for _, _, _, t in cases)
    for name, model in (("store", store_restart.run), ("grant", grant_lifecycle.run),
                        ("answer", answer_lifecycle.run), ("publication", recovery_boundaries.work),
                        ("queue_rollback", recovery_boundaries.queue)):
        states, edges, rounds, _ = model()
        result[name + "_recovery"] = dict(states=states, edges=edges, max_steps=rounds)
    stacks = list(lock_order.STACKS.values())
    pairs = list(combinations_with_replacement(stacks, 2))
    result["blocking_lock_orders"] = len(stacks)
    result["lock_pairs"] = len(pairs)
    result["lock_states"] = sum(lock_order.pair(a, b)[0] for a, b in pairs)
    result["proposed_actor_path_cases"] = actor_paths.evaluate()
    return result


if __name__ == "__main__":
    data = json.dumps(metrics(), indent=2)
    print(data)
    if summary := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as out:
            print("### Core model coverage\n\nCounts per projection. Rust replay runs in the Rust job.\n\n```json", data, "```", sep="\n", file=out)
