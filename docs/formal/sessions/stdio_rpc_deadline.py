"""A request over stdio JSON-RPC ends by its deadline, whether or not the program reads.

Code: src/stdio_rpc.rs `Session::send`, `Session::request`, `write_lines`, `read_lines`
Property: however the program behaves (reads what cpt writes or never does; answers, stays
silent, or asks requests of its own that cpt declines), `request` returns by the deadline
(D1), and the lines waiting to be written never exceed the queue (D2).
Result: holds in every reachable state. The code before (the session wrote the pipe itself)
never returns when the program does not read and the pipe is full: the write blocks the
caller before its deadline is looked at.

Time is in steps of one unit; the caller's steps are urgent (time passes only when the caller
has nothing to do). The pipe holds PIPE lines, the writer's queue QUEUE. The program, if it
reads, takes a line from the pipe; it may answer, or write a request of its own, which cpt
answers with a decline (one more line to write). With the fix the caller hands lines to the
queue without waiting (a full queue fails the session at once) and only the writer thread
waits on the pipe; before, the caller itself waited for room in the pipe.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

DEADLINE, PIPE, QUEUE, ASKS = 3, 1, 2, 3


def model(fixed):
    # state: time, caller pc, lines to write (caller's, before the fix), queue, pipe,
    #        program reads?, answered?, requests the program may still ask
    init = (0, "send", 1, 0, 0, None, False, ASKS)

    def actions(st):
        t, pc, pending, queue, pipe, reads, answered, asks = st
        out = []
        if pc == "done":
            return out
        if reads is None:
            return [("P: reads its input", (t, pc, pending, queue, pipe, True, answered, asks)),
                     ("P: never reads its input", (t, pc, pending, queue, pipe, False, answered, asks))]
        urgent = False
        # The caller.
        if pending:
            if fixed:
                urgent = True
                if queue < QUEUE:
                    out.append(("C: hands a line to the writer", (t, pc, pending - 1, queue + 1, pipe, reads, answered, asks)))
                else:
                    out.append(("C: the queue is full: fail the session", (t, "done", 0, queue, pipe, reads, answered, asks)))
            elif pipe < PIPE:
                urgent = True
                out.append(("C: writes a line to the pipe", (t, pc, pending - 1, queue, pipe + 1, reads, answered, asks)))
            # else: the caller is blocked in write(2) and looks at nothing else.
        elif pc == "send":
            urgent = True
            out.append(("C: waits for the answer", (t, "wait", pending, queue, pipe, reads, answered, asks)))
        elif pc == "wait":
            if answered:
                urgent = True
                out.append(("C: reads the answer", (t, "done", pending, queue, pipe, reads, answered, asks)))
            elif t >= DEADLINE:
                urgent = True
                out.append(("C: late: stop the program", (t, "done", pending, queue, pipe, reads, answered, asks)))
        # The writer thread (with the fix).
        if fixed and queue and pipe < PIPE:
            out.append(("W: writes a line to the pipe", (t, pc, pending, queue - 1, pipe + 1, reads, answered, asks)))
        # The program.
        if reads and pipe:
            out.append(("P: reads a line", (t, pc, pending, queue, pipe - 1, reads, answered, asks)))
            out.append(("P: reads a line and answers", (t, pc, pending, queue, pipe - 1, reads, True, asks)))
        if asks and pc == "wait":
            # A request of its own: the caller declines it (one more line to write).
            out.append(("P: asks a request of its own", (t, pc, pending + 1, queue, pipe, reads, answered, asks - 1)))
        if not urgent and t <= DEADLINE + 1:
            out.append(("time passes", (t + 1, pc, pending, queue, pipe, reads, answered, asks)))
        return out

    def invariant(st):
        t, pc, _, queue, _, _, _, _ = st
        if pc != "done" and t > DEADLINE:
            return f"D1: the request has not returned at time {t}"
        if queue > QUEUE:
            return "D2: the queue grew past its bound"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("D1 a request ends by its deadline; D2 the write queue is bounded")
    ok &= not report("before: the caller writes the pipe itself (expect D1)", check(*model(fixed=False)))
    ok &= report("stdio_rpc: a writer thread and a bounded queue", check(*model(fixed=True)))
    sys.exit(0 if ok else 1)
