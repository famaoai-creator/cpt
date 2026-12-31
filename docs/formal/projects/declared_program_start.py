"""What starts a program the operator's files declare holds the proof that they were checked.

Code: src/ext.rs `require`, `Accepted`; src/worker.rs `call`; src/act.rs `call_via`;
  src/matter.rs `pull`; src/backup.rs `remove_part`; src/cli/commands.rs `COMMANDS`;
  src/cli/records.rs `cpt agreement dispose`; src/mcp/external/connectors.rs `connector`
Property: S (start) a program starts, without the person at a terminal, only from a file the
  person had accepted; D (delete) a disposal deletes what is here though the files wait, and
  what a worker holds is recorded as removed only once that worker ran; L (last) once the
  files are accepted, a disposal that was cut short can still finish
Result: holds. Before, the check hung on the command's row: a command whose row said it runs
  nothing of theirs started an unaccepted program in 3 steps (breaks S). Refusing the whole
  disposal while the files wait breaks D.

Commands: `row` (its row asks for the check), `norow` (its row does not, though it reaches a
program: cpt kit search, matter tick, act deliver, backup pack ... before the fix), `external`
(an external client's connector call, never a person), `dispose`. The person may run any but
`external`. In the fixed model the start takes the proof, so no command reaches it without.

Not claimed: a file changed between the check and its read in the same command. That window is
the one f3_ext_accepted.py describes for every one-shot command; a program that runs is the one
its pin names all the same. A launched session's own connector calls are not here either: a
launch is checked when it starts. Nor are the channel backends, whose commands are checked by
their rows.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

COMMANDS = ("row", "norow", "external", "dispose")


def model(proof=True, disposal_goes_on=True):
    # file, accepted: the version there and the one accepted (None: the first is not yet)
    # run: None or (command, person, pc, proof held); started: (version, accepted then, person)
    # here: the ended agreement's files in the tree; there: the worker's copy
    # said: the copy is recorded as removed; stopped: a disposal ended with files here
    init = ("v0", "v0", None, None, True, True, False, False)

    def actions(s):
        f, acc, run, started, here, there, said, stopped = s
        out = []
        if run is None:
            # A writer acts between commands (see "Not claimed").
            if f == "v0":
                out.append(("writer: the file declares another program", ("v1", acc, None, None, here, there, said, stopped)))
            if f != acc:
                out.append((f"person: cpt ext accept ({f})", (f, f, None, None, here, there, said, stopped)))
            for c in COMMANDS:
                for person in (True, False):
                    if not (c == "external" and person):
                        out.append((f"{c} by {'the person' if person else 'a program'}", (f, acc, (c, person, "begin", False), None, here, there, said, stopped)))
            return out
        c, person, pc, held = run
        end = (f, acc, None, None, here, there, said, stopped)
        ok = person or f == acc
        if pc == "begin":
            looks = c == "row" or proof
            if not looks:
                out.append(("no check", (f, acc, (c, person, "act", True), None, here, there, said, stopped)))
            elif ok:
                out.append(("checked", (f, acc, (c, person, "act", True), None, here, there, said, stopped)))
            elif c == "dispose" and disposal_goes_on:
                out.append(("not accepted: goes on without the worker", (f, acc, (c, person, "act", False), None, here, there, said, stopped)))
            elif c == "dispose":
                out.append(("not accepted: refused", (f, acc, None, None, here, there, said, here)))
            else:
                out.append(("not accepted: refused", end))
        elif pc == "act":
            if c == "dispose":
                here = False
                if not held:
                    out.append(("deletes here; the worker's copy waits", (f, acc, None, None, here, there, said, stopped)))
                    return out
                there, said = False, True
            out.append((f"starts what {f} declares", (f, acc, (c, person, "end", held), (f, acc, person), here, there, said, stopped)))
        else:
            out.append(("ends", end))
        return out

    def invariant(s):
        f, acc, run, started, here, there, said, stopped = s
        if started and not started[2] and started[0] != started[1]:
            return f"S: a program started what {started[0]} declares; accepted was {started[1]}"
        if stopped:
            return "D: what has ended stays here because other files wait"
        if said and there:
            return "D: the worker's copy is recorded as removed and is still there"
        return None

    return init, actions, invariant


def finishes():
    """L: from every state reached, the person's accept and one disposal leave nothing."""
    init, actions, _ = model()
    seen, todo = {init}, [init]
    while todo:
        s = todo.pop()
        for _, n in actions(s):
            if n not in seen:
                seen.add(n)
                todo.append(n)

    def step(s, starts):
        return next(n for name, n in actions(s) if name.startswith(starts))

    for s in seen:
        while s[2] is not None:
            s = actions(s)[0][1]
        if s[0] != s[1]:
            s = step(s, "person: cpt ext accept")
        s = step(s, "dispose by a program")
        while s[2] is not None:
            s = actions(s)[0][1]
        if s[4] or s[5]:
            return False
    print(f"  L: every one of {len(seen)} states can finish the disposal")
    return True


if __name__ == "__main__":
    ok = True
    print("A declared program starts only with the proof that the files were checked")
    ok &= not report("the check on the command's row, before the fix (expect a counterexample)", check(*model(proof=False)))
    ok &= not report("a disposal refused while the files wait (expect a counterexample)", check(*model(disposal_goes_on=False)))
    ok &= report("the start takes the proof; a disposal goes on without the worker", check(*model()))
    ok &= finishes()
    sys.exit(0 if ok else 1)
