"""A note to the person ends by itself when its cause is gone, and is told once per cause.

Code: src/queue.rs `sync`, `standing`, `ended`, `end_loop_informs`, `inform_once`;
src/loops.rs `check_loops`; crates/cpt-services/src/queue.rs `Store::end_informs`
Property: a note is never ended while its cause stands (I1); a note whose cause is gone is
closed by the next end step (I2); a cause is told at most once, also after its note ended (I3)
Result: holds in every reachable state. Known-bad variants give counterexamples: the causes
read before the queue's lock (I1: a note told meanwhile is ended with its cause standing, and
never told again), no end step, the code before this change (I2), a teller that looks only at
open notes (I3)

A cause is a hold (its scope and time), a work's spent rounds (its handoffs) or a loop's stall
(its last success and failures): each new one has a new subject, so a cause that comes back is
a new version. The environment sets a cause (a new version) and lifts it. The teller (any of
`inform_holds`, `tell_rounds_spent`, `check_loops`) reads the cause, then, under the queue's
lock, puts a note of that version unless one of that subject was ever put. The ender (`sync`,
`end_loop_informs`) closes, under the lock, each open note whose cause does not stand.

Not modelled: a teller that read a cause before it was lifted puts its note late; the next end
closes it (I2 covers it from then on). Telling on a channel, and when, is not part of this model.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

VERSIONS = 2


def model(read_outside=False, no_end=False, open_only=False):
    # state: (cause 0|v, next version, teller (pc, read), ender (pc, read), notes, told, left_open)
    # notes[v-1]: "none" | "open" | "closed"; told[v-1]: how often v was told.
    init = (0, 1, ("idle", 0), ("idle", 0), ("none",) * VERSIONS, (0,) * VERSIONS, False)

    def end(notes, standing):
        return tuple("closed" if n == "open" and v + 1 != standing else n for v, n in enumerate(notes))

    def actions(s):
        cause, nxt, (tpc, tread), (epc, eread), notes, told, _ = s
        out = []
        if cause == 0 and nxt <= VERSIONS:
            out.append((f"env: cause {nxt} set", (nxt, nxt + 1, (tpc, tread), (epc, eread), notes, told, False)))
        if cause != 0:
            out.append((f"env: cause {cause} lifted", (0, nxt, (tpc, tread), (epc, eread), notes, told, False)))
        if tpc == "idle":
            out.append(("teller: read the cause", (cause, nxt, ("put", cause), (epc, eread), notes, told, False)))
        else:
            n2, t2 = notes, told
            fresh = tread != 0 and (notes[tread - 1] != "open" if open_only else notes[tread - 1] == "none")
            if fresh:
                n2 = notes[: tread - 1] + ("open",) + notes[tread:]
                t2 = told[: tread - 1] + (told[tread - 1] + 1,) + told[tread:]
            out.append(("teller: put the note under the lock", (cause, nxt, ("idle", 0), (epc, eread), n2, t2, False)))
        if no_end:
            return out
        if read_outside:
            if epc == "idle":
                out.append(("ender: read the causes", (cause, nxt, (tpc, tread), ("end", cause), notes, told, False)))
            else:
                n2 = end(notes, eread)
                left = any(n == "open" and v + 1 != cause for v, n in enumerate(n2))
                out.append(("ender: end the notes under the lock", (cause, nxt, (tpc, tread), ("idle", 0), n2, told, left)))
        else:
            n2 = end(notes, cause)
            out.append(("ender: read the causes and end the notes under the lock", (cause, nxt, (tpc, tread), (epc, eread), n2, told, False)))
        return out

    def invariant(s):
        cause, _, _, _, notes, told, left_open = s
        if cause != 0 and notes[cause - 1] == "closed":
            return f"I1: the note of cause {cause} is ended while the cause stands"
        if left_open:
            return "I2: an end step left a note open whose cause is gone"
        if any(t > 1 for t in told):
            return "I3: a cause is told twice"
        return None

    return init, actions, invariant


def without_end():
    """No end step (the code before): checked by I2 after the cause is gone and a look ran."""
    init, actions, _ = model(no_end=True)

    def acts(s):
        out = actions(s)
        cause, nxt, t, e, notes, told, _ = s
        left = any(n == "open" and v + 1 != cause for v, n in enumerate(notes))
        out.append(("look: sync without ending", (cause, nxt, t, e, notes, told, left)))
        return out

    return init, acts, model()[2]


if __name__ == "__main__":
    ok = True
    print("inform ends: a note ends with its cause, and is told once per cause")
    ok &= not report("causes read before the lock (expect a counterexample)", check(*model(read_outside=True)))
    ok &= not report("no end step, the code before (expect a counterexample)", check(*without_end()))
    ok &= not report("teller looks only at open notes (expect a counterexample)", check(*model(open_only=True)))
    ok &= report("causes read under the lock, told once per subject", check(*model()))
    sys.exit(0 if ok else 1)
