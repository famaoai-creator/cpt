"""A request on the legacy event stream is given up once, and answered once.

Code: src/mcp_bridge.rs `sse` (the loop that sends, the thread that reads the stream, the thread that gives up), `Waiting::overdue`, `SSE_IDLE`
Property: I1 whoever waits for a request gets at most one answer (the connector's, or one error of the bridge); I2 the end of a write is recorded at most once; I3 a request the bridge sent is not left waiting once the stream has said nothing for the limit
Result: holds in all 24 reachable states. Without the note of the ids given up, an answer that comes late is passed on after the error (6 steps); when a request whose POST failed stays among the waiting, it is told twice (6 steps); without the thread that gives up, a request waits for good (3 steps)

One request (a write: `tools/call`) and three threads. One step is one critical section
of the lock around the waiting requests (`pending`), or one line written to the agent:

  sender: put the request among the waiting -> POST it -> on failure take it out again,
          record the write as unanswered and tell the agent
  reader: the connector's answer comes on the stream (at any time after the POST reached
          it, or never) -> take the request out; if it was given up, drop the answer;
          else record the outcome and pass the answer on
  idle:   the stream said nothing for the limit -> take the request out, note its id as
          given up, record the write as unanswered and tell the agent

"Tells the agent" and "records" happen after the lock is let go; they are separate steps
here, so every interleaving of the three threads between them is looked at.

Limits: time is not counted. "The limit passed" may happen at any moment after the
request was put among the waiting, which is more than the code allows (it waits for the
limit since the request was sent and since the stream last said anything), so the
properties hold for every limit. The record itself is `Policy::finish`, which takes the
awaited write under its own lock and so records once whatever calls it (sessions/
s7_bridge_end.py); I2 is checked here without relying on that.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(note_late=True, take_out_on_failed_post=True, gives_up=True):
    # state: (waiting, late, sender, reader, idle, answers, records)
    #   waiting: the request is among the waiting; late: its id is noted as given up
    #   sender: "start" | "put" | "sent" | "failed" | "fail-tell" | "done"
    #   reader: "none" | "came" | "pass" | "done" | "gone"   (the connector's answer on the stream)
    #   idle:   "watch" | "tell" | "done"
    #   answers: lines the agent got for the request; records: ends recorded for the write
    init = (False, False, "start", "none", "watch", 0, 0)

    def actions(s):
        waiting, late, sender, reader, idle, answers, records = s
        out = []
        if sender == "start":
            out.append(("the sender puts the request among the waiting", (True, late, "put", reader, idle, answers, records)))
        elif sender == "put":
            out.append(("the POST reaches the connector", (waiting, late, "sent", reader, idle, answers, records)))
            out.append(("the POST fails", (waiting, late, "failed", reader, idle, answers, records)))
        elif sender == "failed":
            if take_out_on_failed_post:
                # Only the one that takes it out tells: the idle thread may have been first.
                if waiting:
                    out.append(("the sender takes the request out", (False, late, "fail-tell", reader, idle, answers, records)))
                else:
                    out.append(("the sender finds it taken already", (waiting, late, "done", reader, idle, answers, records)))
            else:
                out.append(("the sender leaves the request among the waiting", (waiting, late, "fail-tell", reader, idle, answers, records)))
        elif sender == "fail-tell":
            out.append(("the sender records the write as unanswered and tells the agent", (waiting, late, "done", reader, idle, answers + 1, records + 1)))

        # The connector answers only a request that reached it.
        if reader == "none" and sender == "sent":
            out.append(("the connector's answer comes on the stream", (waiting, late, sender, "came", idle, answers, records)))
            out.append(("the connector goes away without closing the stream", (waiting, late, sender, "gone", idle, answers, records)))
        elif reader == "came":
            if late and note_late:
                out.append(("the reader drops the late answer", (waiting, False, sender, "done", idle, answers, records)))
            elif waiting:
                out.append(("the reader takes the request out", (False, late, sender, "pass", idle, answers, records)))
            else:
                # Not among the waiting and not noted: passed on as the connector's own line.
                out.append(("the reader passes the answer on", (waiting, late, sender, "done", idle, answers + 1, records)))
        elif reader == "pass":
            out.append(("the reader records the outcome and passes the answer on", (waiting, late, sender, "done", idle, answers + 1, records + 1)))

        if gives_up and idle == "watch" and waiting:
            out.append(("the stream said nothing for the limit: the request is taken out and noted", (False, True, sender, reader, "tell", answers, records)))
        elif idle == "tell":
            out.append(("the idle thread records the write as unanswered and tells the agent", (waiting, late, sender, reader, "done", answers + 1, records + 1)))
        return out

    def invariant(s):
        waiting, late, sender, reader, idle, answers, records = s
        if answers > 1:
            return "I1: the agent got two answers to one request"
        if records > 1:
            return "I2: the end of one write was recorded twice"
        # Nothing more can happen, the request was sent, and nobody was told.
        if not actions(s) and sender != "start" and answers == 0:
            return "I3: the request waits for good"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("mcp_bridge::sse: a request is given up once the stream is silent, and answered once")
    good = True
    good &= not report("no note of the ids given up (expect a counterexample)", check(*model(note_late=False)))
    good &= not report("a request whose POST failed stays among the waiting (expect a counterexample)", check(*model(take_out_on_failed_post=False)))
    good &= not report("nothing gives a request up (expect a counterexample)", check(*model(gives_up=False)))
    good &= report("give up once, note the id, drop the late answer", check(*model()))
    sys.exit(0 if good else 1)
