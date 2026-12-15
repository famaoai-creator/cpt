"""A request over stdio JSON-RPC ends by its deadline, whether or not the program reads, and
however many lines it streams.

Code: src/stdio_rpc.rs `Lines::send_line`, `Lines::next`, `write_lines`, `read_lines`,
  `Session::request`; src/ask.rs `Rpc::call`, `stream_json_turn` (cpt ask over the same `Lines`);
  src/interrupt.rs `by` (read by `Lines::next`); src/stdio_rpc.rs `Reader::stdin`, `Reader::wait` (cpt's own
  standard input: the same reader and line limit, with no deadline; D4 as before)
Property: however the program behaves (reads what cpt writes or never does; answers, stays
  silent, or asks requests of its own that cpt declines), a request returns by the deadline
  (D1) and the lines waiting to be written never exceed the write queue (D2). A program that
  streams notifications without end (cpt ask's agent, an MCP server's progress) still has the
  caller's wait end at the deadline (D1), and the lines read and waiting for the caller never
  exceed the read queue (D3). Once cpt is interrupted (a signal to `cpt ask`), the wait ends
  within one slice with `Interrupted`, never read as `Late` (D4).
Result: holds in every reachable state. Before the writer thread (the caller wrote the pipe
  itself) a program that does not read and fills the pipe blocks the caller before its
  deadline is looked at (D1). With an unbounded read queue, a program that writes while
  nobody reads grows it past any bound (D3). With the deadline looked at only when no line
  waits (`recv_timeout` alone), a program that streams faster than cpt reads keeps the caller
  past its deadline (D1). With one `recv_timeout` until the deadline (before the slices), a
  signal is seen only at the deadline, and then as `Late` (D4).

Writing: time is in steps of one unit; the caller's steps are urgent (time passes only when
the caller has nothing to do). The pipe holds PIPE lines, the writer's queue QUEUE. The
program, if it reads, takes a line from the pipe; it may answer, or write a request of its
own, which cpt answers with a decline (one more line to write). With the fix the caller hands
lines to the queue without waiting (a full queue fails the session at once) and only the
writer thread waits on the pipe; before, the caller itself waited for room in the pipe.

Reading: the program writes notifications into its pipe (OUT lines) for as long as it likes,
and may fall silent; it never answers (an answer only ends the wait sooner). The reader thread
moves a line from the pipe to the read queue when there is room (READ lines); the caller takes
a line from the queue and streams it. Handling a line takes time, so time may pass while the
caller works; the caller's return at the deadline is urgent once it is enabled.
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


OUT, READ = 1, 2


def reading(bounded, late_with_lines):
    """bounded: the reader waits for room in a queue of READ. late_with_lines: `next` is late
    past its deadline even with lines waiting."""
    # state: time, caller pc, program's pipe, read queue, program still writing?
    init = (0, "wait", 0, 0, True)

    def actions(st):
        t, pc, pipe, queue, writing = st
        out = []
        if pc == "done":
            return out
        urgent = False
        # The caller, in `next`.
        late = t >= DEADLINE and (late_with_lines or not queue)
        if late:
            urgent = True
            out.append(("C: late: returns", (t, "done", pipe, queue, writing)))
        elif queue:
            out.append(("C: takes a line and streams it", (t, pc, pipe, queue - 1, writing)))
        # The reader thread.
        if pipe and (not bounded or queue < READ):
            out.append(("R: moves a line to the queue", (t, pc, pipe - 1, queue + 1, writing)))
        # The program.
        if writing and pipe < OUT:
            out.append(("P: writes a notification", (t, pc, pipe + 1, queue, writing)))
        if writing:
            out.append(("P: falls silent", (t, pc, pipe, queue, False)))
        if not urgent and t <= DEADLINE:
            out.append(("time passes", (t + 1, pc, pipe, queue, writing)))
        return out

    def invariant(st):
        t, pc, _, queue, _ = st
        if pc != "done" and t > DEADLINE:
            return f"D1: the caller is still waiting at time {t}"
        if queue > READ:
            return "D3: the read queue grew past its bound"
        return None

    return init, actions, invariant


def interrupted(sliced):
    """D4. The program is silent; a signal may come at any time before the deadline. Each
    time step is one slice. `sliced`: `next` waits a slice at a time and looks at the
    interrupt first; before, it waited in one `recv_timeout` until the deadline."""
    # state: time, caller pc, when the signal came (None before), what the wait returned
    init = (0, "wait", None, None)

    def actions(st):
        t, pc, sig, result = st
        out = []
        if pc == "done":
            return out
        urgent = False
        if sig is None and t < DEADLINE:
            out.append(("S: a signal (the interrupt's time is set)", (t, pc, t, result)))
        if sliced and sig is not None:
            urgent = True
            out.append(("C: interrupted: returns", (t, "done", sig, "Interrupted")))
        elif t >= DEADLINE:
            urgent = True
            out.append(("C: late: returns", (t, "done", sig, "Late")))
        if not urgent and t <= DEADLINE:
            out.append(("time passes", (t + 1, pc, sig, result)))
        return out

    def invariant(st):
        t, pc, sig, result = st
        if sig is not None and pc != "done" and t > sig + 1:
            return f"D4: still waiting at time {t}, a slice after the signal at {sig}"
        if sig is not None and result == "Late":
            return "D4: a signal read as Late"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("D1 a request ends by its deadline; D2 the write queue is bounded")
    ok &= not report("before: the caller writes the pipe itself (expect D1)", check(*model(fixed=False)))
    ok &= report("stdio_rpc: a writer thread and a bounded queue", check(*model(fixed=True)))
    print("D1 the wait ends by its deadline however many lines stream; D3 the read queue is bounded")
    ok &= not report("before: the reader's queue is unbounded (expect D3)", check(*reading(bounded=False, late_with_lines=True)))
    ok &= not report("before: late only when no line waits (expect D1)", check(*reading(bounded=True, late_with_lines=False)))
    ok &= report("stdio_rpc and ask: a bounded read queue, late with lines waiting", check(*reading(bounded=True, late_with_lines=True)))
    print("D4 an interrupt ends the wait within a slice, as Interrupted, not Late")
    ok &= not report("before: one recv_timeout until the deadline (expect D4)", check(*interrupted(sliced=False)))
    ok &= report("Lines::next: a slice at a time, the interrupt looked at first", check(*interrupted(sliced=True)))
    sys.exit(0 if ok else 1)
