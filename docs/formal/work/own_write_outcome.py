"""A write cpt makes itself over HTTP/SSE is an error only when the connector answered one.

Code: src/mcp_bridge.rs `no_answer` (with `http`, `sse`), src/act.rs `call`,
crates/cpt-services/src/act.rs `outcome_of`, src/stdio_rpc.rs `Session::request`
Property: a reversible write that cpt asks again after an `error` is never made twice (I1);
cpt does not wait out its time limit for an answer the bridge knows cannot come (I2); an error
the connector itself answered is recorded `error`, whatever its words (I3); a request of the
connector's own that carries the call's id is not read as the call's answer (I4)
Result: holds in every reachable state. The code before (the bridge answers cpt with an error
of its own, or with nothing) breaks I1 (a 502 after the write is made, asked again after the
unhold: made twice) and I2 (a 202: the time limit). Telling the bridge's error apart by its
text breaks I3 (a connector that says "cannot reach the connector"). Matching the answer by
its id alone (`call` before stdio_rpc) breaks I4: the connector's own request is read `ok`

One write, asked at most twice (a reversible `do` is asked again after an `error` once a
person lifts the hold; after `unknown` only once someone who checked says it was not made).
Connector: makes the write and answers; answers on a line over stdio_rpc's LINE_LIMIT (read
  as no answer: the session fails at once); asks a request of its own with the call's id;
  answers with its own error (nothing made; its text may be the bridge's own words); or its
  answer is lost, before or after the write is made,
  either with a status (a gateway's 502, the connection lost) or with nothing to read (202, an
  empty body, a stream that ends).
Bridge, once it knows no answer can come: `end` closes its output (now, with `--own-call`);
  `fail` (before) writes an error of its own for a status and nothing otherwise; `text` writes
  an error of its own in each case, which cpt recognises by its words.
cpt (`call`): reads the bridge's output (an answer, an error, its end) or times out.
The person who checks says the truth.

Not modelled: an error answered to `initialize` (the call is not sent: nothing made); the
bridge's refusals before a call is sent (url_refusal: nothing made, an error
is right); command connectors (their end was already read as unknown); the session's bridge,
which still answers its agent with an error (its writes are recorded by the bridge itself); a
connector that makes the write after cpt stopped waiting (the person's check covers it).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ASKS = 2


def model(bridge="end", by_id_only=False):
    # state: (pc, asks, writes, made_now, conn, pipe, knows, outcome, said, timed_out_knowing, last_pipe)
    init = ("call", 0, 0, False, None, None, False, None, None, False, None)

    def actions(s):
        pc, asks, writes, made_now, conn, pipe, knows, outcome, said, late, last = s
        out = []

        def put(**k):
            names = ("pc", "asks", "writes", "made_now", "conn", "pipe", "knows", "outcome", "said", "late", "last")
            cur = dict(zip(names, s))
            cur.update(k)
            return tuple(cur[n] for n in names)

        if pc == "call" and asks < ASKS:
            out.append(("cpt: asks the connector", put(pc="wait", asks=asks + 1, made_now=False, conn="pending", pipe=None, knows=False)))
        if pc == "wait" and conn == "pending" and pipe is None:
            out.append(("connector: makes the write, answers ok", put(conn="over", writes=writes + 1, made_now=True, pipe="ok")))
            out.append(("connector: makes the write, answers on a line over the limit",
                        put(conn="over", writes=writes + 1, made_now=True, pipe="long")))
            out.append(("connector: asks a request of its own with the call's id", put(pipe="req")))
            out.append(("connector: answers its own error", put(conn="over", pipe="err_conn")))
            out.append(("connector: answers its own error in the bridge's words", put(conn="over", pipe="err_imit")))
            for after in (False, True):
                for how in ("status", "silent"):
                    made = "after the write" if after else "before the write"
                    out.append(
                        (f"connector: answer lost ({how}) {made}", put(conn=how, writes=writes + after, made_now=after))
                    )
        if pc == "wait" and conn in ("status", "silent") and not knows:
            if bridge == "end":
                out.append(("bridge: no answer can come, ends", put(knows=True, pipe="eof")))
            elif bridge == "fail":
                out.append(("bridge: no answer can come, " + ("an error of its own" if conn == "status" else "says nothing"),
                            put(knows=True, pipe="err_bridge" if conn == "status" else None)))
            else:
                out.append(("bridge: no answer can come, an error in its own words", put(knows=True, pipe="err_bridge")))
        if pc == "wait" and pipe == "req" and not by_id_only:
            out.append(("cpt: declines the connector's request, waits on", put(pipe=None)))
        elif pc == "wait" and pipe is not None:
            if pipe in ("ok", "req"):
                got = "ok"
            elif pipe in ("eof", "long"):
                got = "unknown"
            elif bridge == "text" and pipe in ("err_bridge", "err_imit"):
                got = "unknown"
            else:
                got = "error"
            out.append((f"cpt: reads {pipe}: {got}", put(pc="done", outcome=got, last=pipe, pipe=None)))
        if pc == "wait" and pipe is None:
            out.append(("cpt: time limit: unknown", put(pc="done", outcome="unknown", late=late or knows, last=None)))
        if pc == "done" and asks < ASKS:
            if outcome == "error":
                out.append(("person: lifts the hold after the answer; asked again", put(pc="call", outcome=None)))
            if outcome == "unknown" and said is None:
                word = "made" if made_now else "not-made"
                out.append((f"person: checks, says {word}", put(pc="call" if word == "not-made" else "done", said=word if word == "made" else None)))
        return out

    def invariant(s):
        pc, asks, writes, made_now, conn, pipe, knows, outcome, said, late, last = s
        if writes > 1:
            return "I1: the write was made twice"
        if late:
            return "I2: cpt waited out its time limit for an answer that could not come"
        if outcome == "unknown" and last in ("err_conn", "err_imit"):
            return "I3: the connector's own error was recorded unknown"
        if outcome == "ok" and last == "req":
            return "I4: the connector's own request was read as the call's answer"
        return None

    return init, actions, invariant


def only(m, tag):
    init, actions, invariant = m
    return init, actions, lambda s: (lambda w: w if w and w.startswith(tag) else None)(invariant(s))


if __name__ == "__main__":
    ok = True
    print("own write outcome: an error only when the connector answered one")
    ok &= not report("before: the bridge's error read as the connector's (expect I1)", check(*only(model("fail"), "I1")))
    ok &= not report("before: nothing said on a 202 (expect I2)", check(*only(model("fail"), "I2")))
    ok &= not report("told apart by the text (expect I3)", check(*only(model("text"), "I3")))
    ok &= not report("before: the answer matched by its id alone (expect I4)", check(*only(model("end", by_id_only=True), "I4")))
    ok &= report("the bridge ends when no answer can come", check(*model("end")))
    sys.exit(0 if ok else 1)
