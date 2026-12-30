"""Caller verification when cwd is outside any managed tree, and console tree binding.

Code: src/main.rs `session_evidence_for`, `evidence_of`, src/life.rs `active_launch_pids`, src/console.rs `held`
Property: a running agent session cannot pass as the operator by changing cwd outside every managed tree, and a console grant for one tree cannot act outside any tree.
Result: All 48 session states and 3 console bindings hold. A SessionEnd event can precede process exit. The marker is evidence until exit.
"""
import sys


LOCATIONS = ("in_tree", "outside_tree")
LIVE = ("active_same_tree", "active_other_tree", "end_reported_still_running")
INVALID = ("corrupt_state", "linked_record", "wrong_run", "invalid_pid")
LAUNCH_STATES = ("none", *LIVE, *INVALID)
CHAIN_STATES = ("match", "clean", "cut")
CONSOLE_ROOTS = ("same_tree", "outside_tree", "other_tree")


def session_is_outside(loc, launch, chain, cwd_only=False, clear_on_hook=False):
    if cwd_only and loc == "outside_tree":
        return True
    if launch in INVALID:
        return False
    marker = launch in LIVE and not (clear_on_hook and launch == "end_reported_still_running")
    unfinished = loc == "in_tree" and launch == "active_same_tree"
    has_candidate = unfinished or (not cwd_only and marker)
    if not has_candidate:
        return True
    if chain in ("match", "cut"):
        return False
    return True


def console_allowed(grant_root, caller_root, require_root=True):
    if caller_root == "outside_tree":
        return not require_root
    return caller_root == grant_root


def check(cwd_only=False, require_root=True, clear_on_hook=False):
    bad = []
    for loc in LOCATIONS:
        for launch in LAUNCH_STATES:
            for chain in CHAIN_STATES:
                outside = session_is_outside(loc, launch, chain, cwd_only=cwd_only, clear_on_hook=clear_on_hook)
                running = launch in LIVE
                if running and chain in ("match", "cut") and outside:
                    bad.append(("session_escaped", loc, launch, chain))
                if launch in INVALID and outside:
                    bad.append(("corrupt_state_swallowed", loc, launch, chain))
    for caller_root in CONSOLE_ROOTS:
        allowed = console_allowed("same_tree", caller_root, require_root=require_root)
        if caller_root != "same_tree" and allowed:
            bad.append(("console_escaped_tree", caller_root))
    return bad


def main():
    total = len(LOCATIONS) * len(LAUNCH_STATES) * len(CHAIN_STATES)
    bad = check()
    if bad:
        print(f"session_outside_tree: {len(bad)} broken invariant(s): {bad[0]}")
        return 1
    broken_cwd = check(cwd_only=True)
    if not broken_cwd:
        print("session_outside_tree: cwd_only variant produced no counterexample")
        return 1
    if not check(clear_on_hook=True):
        print("session_outside_tree: early marker cleanup produced no counterexample")
        return 1
    broken_console = check(require_root=False)
    if not broken_console:
        print("session_outside_tree: optional console root variant produced no counterexample")
        return 1
    print(f"session_outside_tree: all {total} session states and {len(CONSOLE_ROOTS)} console bindings hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
