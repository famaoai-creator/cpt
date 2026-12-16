"""Check both hook snapshots and the whole tool batch before any execution.

Code: crates/cpt-adapter/src/ask_event/rpc.rs trust_cpt_hooks, crates/cpt-adapter/src/llm_api.rs Reply::checked,
    src/agent.rs Agent::run_turn
Property: A Codex session starts only with the same nonempty multiset of hooks
    on both reads and all trusted on the second. No valid prefix executes when
    a later call has invalid arguments, a duplicate id or a truncated response.
Result: Both properties hold in 125 reachable states. The previous code
    opened when the second list was empty and dispatched a truncated call.
    Each counterexample takes one step.

Each hook number stands for a (command, key, hash) tuple. The trust flag on the
second list is the conjunction of individual flags. Each batch item is its
call id or None for malformed fields. The two gates run on separate paths.
"""
from collections import Counter
from itertools import product
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check, report


def sequences(values):
    return [s for size in range(3) for s in product(values, repeat=size)]


def model(old_hooks=False, old_batch=False):
    hooks = sequences((1, 2))
    batches = sequences((1, 2, None))

    def actions(state):
        if state == ():
            for first, last, trusted in product(hooks, hooks, (False, True)):
                opened = bool(first) and trusted and (old_hooks or sorted(first) == sorted(last))
                yield f"list {first} then {last}, open={opened}", ("open", first, last, trusted, opened)
            for calls, full in product(batches, (False, True)):
                valid = full and None not in calls and len(set(calls)) == len(calls)
                dispatched = bool(calls) and calls[0] is not None and (old_batch or valid)
                yield f"batch {calls}, complete={full}, dispatch={dispatched}", ("call", calls, full, dispatched)

    def invariant(state):
        if not state:
            return
        if state[0] == "open":
            _, first, last, trusted, opened = state
            if opened != (trusted and bool(last) and Counter(first) == Counter(last)):
                return "open disagrees with verified hooks"
        else:
            _, calls, full, dispatched = state
            expected = bool(calls) and full and all(x is not None and calls.count(x) == 1 for x in calls)
            if dispatched != expected:
                return "dispatch disagrees with batch validity"

    return (), actions, invariant


if __name__ == "__main__":
    ok = not report("old hook recheck", check(*model(old_hooks=True)))
    ok &= not report("old batch", check(*model(old_batch=True)))
    ok &= report("both checks", check(*model()))
    sys.exit(0 if ok else 1)
