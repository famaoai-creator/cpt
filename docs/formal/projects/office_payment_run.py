"""A transfer file exists only after the person's yes, and no bill is in two of them.

Code: kits/solo-office/bin/office.py `pay_plan`, `pay_file`, `pay_cancel`, `undo`; officelib.py `batch_state`
Property: over any order of planning, answering, making the file, cancelling, the bank showing it paid, taking that answer back, and planning again, where each command may die between its steps, a transfer file exists only for a run the person said yes to, and one bill is never in the files of two runs
Result: holds in every reachable state. Leaving the file when a run is cancelled, removing it only for a run already marked written, making the file without the answer, or letting go of the run when a bank row is undone each give a counterexample

The commands run one at a time (`locked`), so they interleave only by dying. One bill and
three runs are enough: a run takes the bill only when no live run holds it. A file already
given to the bank is outside: the cancel says to cancel it there too.
"""

RUNS = 3
# A run is (state, answer, file): state None | asked | written | cancelled, or (done, the state before).
NONE = (None, None, False)


def steps(state, variant):
    runs = list(state)

    def now(n, run):
        return tuple(run if i == n else r for i, r in enumerate(runs))

    # A paid bill is not open, and one whose bank row was undone still belongs to its run.
    held = any(s in ("asked", "written") or isinstance(s, tuple) for s, _, _ in runs)
    for n, (s, answer, file) in enumerate(runs):
        if s is None:
            if not held:
                yield now(n, ("asked", None, False))  # the question first, then the line: dying between leaves no run
            break
        if s == "asked" and answer is None:
            yield now(n, (s, "yes", file))
            yield now(n, (s, "no", file))
        if isinstance(s, tuple):  # undo: the run is what it was before the row
            yield now(n, ("cancelled" if variant == "undo-lets-go" else s[1], answer, file))
        if s in ("asked", "written"):
            yield now(n, (("done", s), answer, file))  # a bank row settles the bill
            if answer == "yes" or variant == "no-answer":
                yield now(n, (s, answer, True))  # died after the file, before the line
                yield now(n, ("written", answer, True))
            elif answer == "no":
                yield now(n, ("cancelled", answer, file))
            if variant == "keep-file" or (variant == "written-only" and s != "written"):
                yield now(n, ("cancelled", answer, file))
            else:
                yield now(n, (s, answer, False))  # died after the file went, before the line
                yield now(n, ("cancelled", answer, False))


def check(variant=None):
    todo = [(NONE,) * RUNS]
    seen = set(todo)
    while todo:
        state = todo.pop()
        files = [r for r in state if r[2]]
        if len(files) > 1 or any(answer != "yes" for _, answer, _ in files):
            return state, len(seen)
        for new in steps(state, variant):
            if new not in seen:
                seen.add(new)
                todo.append(new)
    return None, len(seen)


if __name__ == "__main__":
    bad, count = check()
    if bad:
        raise SystemExit(f"counterexample: {bad}")
    print(f"the payment run: holds ({count} states)")
    for variant in ("keep-file", "written-only", "no-answer", "undo-lets-go"):
        bad, _ = check(variant)
        if not bad:
            raise SystemExit(f"{variant}: expected a counterexample")
        print(f"{variant}: counterexample {bad}")
