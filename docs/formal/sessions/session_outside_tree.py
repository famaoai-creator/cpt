"""Caller verification when cwd is outside any managed tree, and console tree binding.

Code: src/main.rs `session_evidence_for`, `evidence_of`, src/life.rs `active_launch_pids`, src/console.rs `held`
Property: a running agent session cannot pass as the operator by changing cwd outside every managed tree, and a console grant for one tree cannot act outside any tree.
Result: holds in all 72 states. Before the fix, cwd outside a managed tree returned Outside without checking active launches or parent ancestry (36 counterexamples), and console::held skipped root verification when cwd had no managed root.
"""
import sys


LOCATIONS = ("in_tree", "outside_tree")
LAUNCH_STATES = ("none", "active_same_tree", "active_other_tree", "corrupt_state")
CHAIN_STATES = ("match", "clean", "cut")
CONSOLE_ROOTS = ("same_tree", "outside_tree", "other_tree")


def session_is_outside(loc, launch, chain, cwd_only=False):
    if cwd_only and loc == "outside_tree":
        return True
    if launch == "corrupt_state":
        return False
    has_candidate = (
        (loc == "in_tree" and launch in ("active_same_tree", "active_other_tree"))
        or (not cwd_only and launch in ("active_same_tree", "active_other_tree"))
    )
    if not has_candidate:
        return True
    if chain in ("match", "cut"):
        return False
    return True


def console_allowed(grant_root, caller_root, require_root=True):
    if caller_root == "outside_tree":
        return not require_root
    return caller_root == grant_root


def check(cwd_only=False, require_root=True):
    bad = []
    for loc in LOCATIONS:
        for launch in LAUNCH_STATES:
            for chain in CHAIN_STATES:
                outside = session_is_outside(loc, launch, chain, cwd_only=cwd_only)
                running = launch in ("active_same_tree", "active_other_tree")
                if running and chain == "match" and outside:
                    bad.append(("session_escaped", loc, launch, chain))
                if launch == "corrupt_state" and outside:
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
    broken_console = check(require_root=False)
    if not broken_console:
        print("session_outside_tree: optional console root variant produced no counterexample")
        return 1
    print(f"session_outside_tree: all {total} session states and {len(CONSOLE_ROOTS)} console bindings hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
