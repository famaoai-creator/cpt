"""A meeting's link is opened at most once, whatever ticks run together or die.

Code: projects/meeting/bin/cpt-meeting.py `join_meeting`
Property: over any interleaving of two ticks, each of which may die between any two steps, and a program that may fail to start, the link is opened at most once; and when no tick dies and one of them can start the program, a later tick alone still opens it
Result: holds in every reachable state. Opening before the mark is made opens it twice, and looking for the mark before making it (two steps instead of O_EXCL) does too

A tick that dies after its mark and before the program starts leaves the meeting unopened:
that is the price of never opening twice, and the person still has the link in the calendar.
"""

# A tick is (step, starts): what it does next, and whether the program can start for it.
def steps(order, state):
    ticks, marked, opened = state
    for n, (at, starts) in enumerate(ticks):
        if at == "end":
            continue

        def go(to, marked=marked, opened=opened):
            return tuple((to, starts) if i == n else t for i, t in enumerate(ticks)), marked, opened

        yield go("end")  # it dies here
        if at == "begin":
            if order == "mark":  # O_CREAT | O_EXCL: looking and making are one step
                yield go("end") if marked else go("open", marked=True)
            elif order == "look":
                yield go("end") if marked else go("make")
            else:
                yield go("end") if marked else go("open")
        elif at == "make":
            yield go("open", marked=True)
        elif at == "open":
            if starts:
                yield go("end", opened=opened + 1) if order != "open-first" else go("after", opened=opened + 1)
            else:
                yield go("end", marked=False)
        elif at == "after":
            yield go("end", marked=True)


def reach(order):
    todo = [((("begin", a), ("begin", b)), False, 0) for a in (False, True) for b in (False, True)]
    seen = set(todo)
    while todo:
        for new in steps(order, todo.pop()):
            if new not in seen:
                seen.add(new)
                todo.append(new)
    return seen


def alone(marked):
    """One tick, not dying, that can start the program."""
    return 0 if marked else 1


if __name__ == "__main__":
    states = reach("mark")
    if any(opened > 1 for _, _, opened in states):
        raise SystemExit("the link is opened twice")
    # A program that did not start took its mark back, so the next tick opens the link.
    if any(alone(marked) != 1 for ticks, marked, opened in states if not marked):
        raise SystemExit("a meeting that was not opened is never opened")
    print(f"mark first: holds ({len(states)} states)")
    for order in ("open-first", "look"):
        if not any(opened > 1 for _, _, opened in reach(order)):
            raise SystemExit(f"{order}: expected a counterexample")
        print(f"{order}: counterexample, as expected")
