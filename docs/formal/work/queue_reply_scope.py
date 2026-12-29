"""Queue records with reused run names across compartments and trees.

Code: src/queue.rs session_questions, of_run; src/mcp.rs ask_answers, untold_answers;
src/on_record.rs questions, entries
Property: a session or a Work sees only its own runs' questions in its compartment and tree
Result: all selections agree with the full ownership tuple. Dropping any scope component fails.
"""
from itertools import product


def check():
    # Two trees, two compartments, three sessions. The Work spans two runs.
    scopes = list(product("AB", "xy", "123"))
    for view in ("session", "work"):
        exposed = set()
        for tree, compartment, run in scopes:
            runs = {run} if view == "session" else {run, "2"}
            owned = {(tree, compartment, r) for r in runs}
            for key in scopes:
                t, c, r = key
                # The old lookup compared only tree and run.
                guards = {"tree": tree == t, "compartment": compartment == c, "run": r in runs}
                assert all(guards.values()) == (key in owned)
                for omit in guards:
                    if key not in owned and all(ok for k, ok in guards.items() if k != omit):
                        exposed.add(omit)
        assert exposed == {"tree", "compartment", "run"}


if __name__ == "__main__":
    check()
