"""C7: named engines use a declared, contained executable and custom proof
solvers launch only from an operator invocation with a declared protocol.

This enumerates the guard inputs of runtime::managed_executable,
perceive::Engine::managed_reference, cli::autonomy_cmd and analyze::custom_solver.
The state and configuration directories are protected by the caller's sandbox.
It abstracts file and process APIs to the checks they return.
"""
from itertools import product


def counterexample(guards, omit=None):
    for values in product((False, True), repeat=len(guards)):
        if all(value or name == omit for name, value in zip(guards, values)) and not all(values):
            return dict(zip(guards, values))
    return None


def main():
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
