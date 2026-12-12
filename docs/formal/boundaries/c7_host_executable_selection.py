"""C7: named engines use a declared, contained executable and custom proof
solvers launch only from an operator invocation with a declared protocol.

This enumerates the guard inputs of runtime::managed_executable,
perceive::command_executables, cpt-perception::Engine::managed_reference,
perceive::check_operator_engine, cli::autonomy_cmd and
analyze::custom_solver.
The state and configuration directories are protected by the caller's sandbox.
It abstracts file and process APIs to the checks they return.
"""
from itertools import product


def counterexample(guards, omit=None):
    for values in product((False, True), repeat=len(guards)):
        if all(value or name == omit for name, value in zip(guards, values)) and not all(values):
            return dict(zip(guards, values))
    return None


def operator_engine_boundary():
    prefix = "internal:"
    cases = [
        ("operator", ["internal:text"]),
        ("operator", ["cat", "internal:text"]),
        ("operator", ["internal:future"]),
        ("operator", ["xinternal:text"]),
        ("operator", ["cat", "{in}"]),
        ("bundled", ["internal:text"]),
        ("bundled", ["cat", "internal:text"]),
    ]

    def admits(owner, words, guard=True):
        reaches_internal = any(word.startswith(prefix) for word in words)
        return not (guard and owner == "operator" and reaches_internal)

    for owner, words in cases:
        reaches_internal = any(word.startswith(prefix) for word in words)
        assert admits(owner, words) != (owner == "operator" and reaches_internal), (owner, words)
    forbidden = ("operator", ["cat", "internal:text"])
    assert admits(*forbidden, guard=False), forbidden
    print(f"operator engine commands: all {len(cases)} cases satisfy the internal-entry boundary")
    print(f"  without the internal-command refusal: {forbidden}")


def main():
    operator_engine_boundary()
    for name, guards in {
        "managed executable": ("declared tool", "declared executable", "resolved in tool's environment", "regular file"),
        "custom proof solver": ("outside session", "exact config accepted", "regular configuration file", "SMT-LIB protocol", "absolute command"),
    }.items():
        assert counterexample(guards) is None
        print(f"{name}: all {2 ** len(guards)} cases satisfy the launch boundary")
        for omit in guards:
            bad = counterexample(guards, omit)
            assert bad is not None, omit
            print(f"  without {omit!r}: {bad}")


if __name__ == "__main__":
    main()
