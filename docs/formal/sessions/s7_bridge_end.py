"""S8: how a session's inline writes end when the connector does (src/mcp_bridge.rs
run_stdio, Policy::write, Policy::outcome, Policy::ended).

Two threads of one bridge, and the connector:
  main       for each of two calls: decide it (the write's fate says executing), put it among
             the awaited ones, send it to the connector (a send to a connector that ended
             fails, and main stops reading). The session may close its side before any call.
             Then: closing = true, close the connector's stdin, wait for the connector (one
             that hangs is killed), join the reader, exit.
  reader     reads the connector's answers; at each, takes the write from the awaited ones and
             records it (ok). At the end of the connector's output: ended, then exit(1) unless
             closing.
  connector  answers a call it got, or ends, at any time.

before the fix: the reader calls `ended` only when closing is not set; main calls it too when
  a send fails; a decision and its place among the awaited writes are two steps.
fixed: the reader calls `ended` always, main never; `ended` closes the list of awaited writes,
  and a decision is one step with its place there (one lock), refused once the list is closed.
without the lock: the fix, with the decision and its place still two steps.

Properties, once the bridge ended (all the session can see):
  no write is left executing; a write whose answer the reader could read is not unknown.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

CALLS = 2


def model(always, lock):
    # state: main pc, reader pc, call being made, fates, awaited, connector's inbox, pipe of
    #        answers, connector alive, closing, over, what the reader or main drained
    init = ("read", "read", 0, ("none",) * CALLS, (), (), (), True, False, False, (), ())

    def actions(st):
        m, r, n, fates, awaited, inbox, pipe, alive, closing, over, mine, his = st
        out = []

        def put(label, **kw):
            d = dict(m=m, r=r, n=n, fates=fates, awaited=awaited, inbox=inbox, pipe=pipe, alive=alive, closing=closing, over=over, mine=mine, his=his)
            d.update(kw)
            out.append((label, tuple(d[k] for k in ("m", "r", "n", "fates", "awaited", "inbox", "pipe", "alive", "closing", "over", "mine", "his"))))

        def fate(i, what):
            return fates[:i] + (what,) + fates[i + 1:]

        if m == "exit":
            return out

        # the connector
        if alive:
            if inbox:
                put(f"C: answers call {inbox[0]}", inbox=inbox[1:], pipe=pipe + (inbox[0],))
            put("C: ends", alive=False)

        # main
        if m == "read":
            put("M: the session closed its side", m="close")
            if n < CALLS:
                if lock and over:
                    put(f"M: refuses write {n}: the connector ended", n=n + 1)
                elif lock:
                    put(f"M: decides write {n}, awaited", m="send", fates=fate(n, "executing"), awaited=awaited + (n,))
                else:
                    put(f"M: decides write {n}: executing", m="await", fates=fate(n, "executing"))
        elif m == "await":
            put(f"M: write {n} is awaited", m="send", awaited=awaited + (n,))
        elif m == "send":
            if alive:
                put(f"M: sends call {n}", m="read", n=n + 1, inbox=inbox + (n,))
            elif always:
                put(f"M: cannot send call {n}", m="close")
            else:
                put(f"M: cannot send call {n}: ended, takes {awaited}", m="record", mine=awaited, awaited=())
        elif m == "record":
            if mine:
                put(f"M: records write {mine[0]} unknown", mine=mine[1:], fates=fate(mine[0], "unknown"))
            else:
                put("M: recorded", m="close")
        elif m == "close":
            put("M: closing", m="join", closing=True)
        elif m == "join" and r == "done":
            put("M: joins the reader, exits", m="exit")

        # the reader
        if r == "read":
            if pipe:
                i = pipe[0]
                if i in awaited:
                    put(f"R: records the answer to write {i}", pipe=pipe[1:], awaited=tuple(a for a in awaited if a != i), fates=fate(i, "ok"))
                else:
                    put(f"R: the answer to write {i}, not awaited", pipe=pipe[1:])
            elif not alive:
                if always:
                    put(f"R: end of output: ended, takes {awaited}", r="record", his=awaited, awaited=(), over=True)
                elif closing:
                    put("R: end of output, closing", r="done")
                else:
                    put(f"R: end of output: ended, takes {awaited}", r="record", his=awaited, awaited=())
        elif r == "record":
            if his:
                put(f"R: records write {his[0]} unknown", his=his[1:], fates=fate(his[0], "unknown"))
            elif always and closing:
                put("R: recorded, closing", r="done")
            else:
                put("R: exit(1)", m="exit")
        return out

    def invariant(st):
        m, fates, pipe = st[0], st[3], st[6]
        if m != "exit":
            return None
        if "executing" in fates:
            return f"the bridge ended and write {fates.index('executing')} still reads as being made"
        # An answer taken from the pipe after main drained its write is lost as well, but one
        # still in the pipe is enough to show it.
        if any(fates[i] == "unknown" for i in pipe):
            return "the bridge ended with an answer unread"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("S8 a session's writes when its connector ends")
    ok &= not report("before the fix (expect a write left as being made)", check(*model(False, False)))
    ok &= not report("recorded always, the decision not under the lock (expect the same)", check(*model(True, False)))
    ok &= report("as fixed", check(*model(True, True)))
    sys.exit(0 if ok else 1)
