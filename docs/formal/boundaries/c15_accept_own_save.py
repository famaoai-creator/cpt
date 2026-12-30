"""C15: a save on the console's page is accepted with it (projects/console/src/own.rs).

The person sets something on the page and saves. The console reads which files are accepted,
reads the file, writes the person's change over what it read (cpt refuses the write when the
file is not that any more), and accepts the file by the sha256 it wrote. A program of the
operator may write the file at any moment (U: content the person has not seen).

Invariant: nothing the person has not seen is in what is accepted. Content is the set of what
is in the file: writing P over U keeps U in it.
What else makes a save wait (a file that holds limits, an item that deserves a look, a change
not shown whole) only takes accepts away, so it is left out here (own.rs tests it).
Before: `cpt ext accept` of everything, by the person, in a second step. Accepting on save
without comparing the base, or accepting the file as it then is, is not enough.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

CLEAN = frozenset()


def model(compare_base, by_sha):
    # state: (file, accepted, pc, base, read, wrote)
    init = (CLEAN, CLEAN, "start", None, None, None)

    def actions(s):
        file, ok, pc, base, read, wrote = s
        acts = []
        if "U" not in file:
            acts.append(("a program writes the file", (file | {"U"}, ok, pc, base, read, wrote)))
        if pc == "start":
            acts.append(("save: is the file as accepted?", (file, ok, "base", ok if file == ok else "waits", read, wrote)))
        elif pc == "base":
            acts.append(("save: reads the file", (file, ok, "read", base, file, wrote)))
        elif pc == "read":
            if file != read:
                acts.append(("save: the file changed: refused", (file, ok, "refused", base, read, wrote)))
            else:
                acts.append(("save: writes over what it read", (read | {"P"}, ok, "wrote", base, read, read | {"P"})))
        elif pc == "wrote":
            if compare_base and read != base:
                acts.append(("save: not over accepted content: waits", (file, ok, "waits", base, read, wrote)))
            elif by_sha and file != wrote:
                acts.append(("save: not what it wrote: waits", (file, ok, "waits", base, read, wrote)))
            else:
                acts.append(("save: accepts", (file, file, "done", base, read, wrote)))
        return acts

    def invariant(s):
        return "accepted what the person has not seen" if "U" in s[1] else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C15 a save accepts the person's own change and nothing else")
    ok &= not report("the base is not compared (expect a counterexample)", check(*model(compare_base=False, by_sha=True)))
    ok &= not report("the file as it then is (expect a counterexample)", check(*model(compare_base=True, by_sha=False)))
    ok &= report("over accepted content, by the sha256 it wrote", check(*model(compare_base=True, by_sha=True)))
    sys.exit(0 if ok else 1)
