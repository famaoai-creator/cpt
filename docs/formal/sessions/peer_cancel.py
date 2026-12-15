"""Ending a talk peer: the starter's End cuts the peer wherever it is, and nothing of it is
started or mailed after the End.

Code: src/stdio_rpc.rs `Cancel`, `Reader::next`, `Reader::take`, `Failure::Cancelled`;
  src/ask.rs `Request::cancel`, `Session::open`, `Session::run`, `Session::turn_with`,
  `close_all`, `failed_to_open`, `CLOSE_GRACE`, `CLOSE_GONE`; src/mcp.rs `PeerHandle::end`,
  `PeerJob::drive_inner`, `PeerJob::talk`, `Server::end_talks`, the `talk_end` tool
Property: a peer is a `PeerJob` thread holding an `ask::Session`: it opens the session, waits
  for its launch to be recorded, then takes the starter's messages one at a time, each a turn,
  each answer mailed to the starter. The starter (`talk_end`, or the end of `cpt mcp`'s input)
  ends it at a time of its choosing: before the open is answered, while the launch is looked
  for, between turns, with messages still queued, or in the middle of a turn. The agent may
  answer its open and its turns, or never; it may end when its input closes, or not.
  PC1 from the End, the peer's group is empty, and (once its launch was known) its end
  recorded, within SLICE + CLOSE_GRACE + CLOSE_GONE + REC, whatever the turn's time;
  PC2 no prompt is sent to the agent after the End (a message still queued is dropped);
  PC3 a turn the End cut is never mailed as the peer's answer.
Result: holds in every reachable state (the End at any time up to LATEST, up to two queued
  messages; 47,343 states). Before (End seen only between turns, as a message in the
  queue): the open, the wait for the launch and a turn in progress each run to their time
  (PC1). With the cancel looked at only in the waits (no look at
  the top of the loop), a message queued before the End is sent to the agent (PC2). With a
  cancel per turn (cleared as each turn starts), an End while a message waits is lost and
  that turn runs to its time (PC1). With a
  `Session::run` that looks only at the interrupt, an End while the launch is looked for
  waits out its 15 s (PC1). With the reply mailed whatever cut the turn, a cut turn is mailed
  (PC3). Stated exceptions, not modelled: an End during the open stops the agent (the open
  fails at once and the agent is stopped within 2 s) but records nothing: its end is recorded
  by the close of the starter's `cpt ask` (peers by record) or by the sweep. A turn that
  completed in the same instant as the End is not mailed either (the decision is one look at
  the cancel). Under `cpt ask`, an interrupt ends the same waits (stop_chain.py).

Time is in ticks of one SLICE; the job's steps are urgent (time passes only when it waits).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# The open's time (Codex's boot, shortened), the wait for the launch, a turn's time (600 s,
# shortened: anything past the bound shows it), CLOSE_GRACE, CLOSE_GONE, one recording, the
# open's failure grace; the latest End and the most messages the starter sends.
BOOT, RUNWAIT, TURN, GRACE, GONE, REC, OPENFAIL = 20, 15, 30, 10, 2, 1, 2
LATEST, SAYS = 4, 2
BOUND = 1 + GRACE + GONE + REC


def model(token=True, top_check=True, clear_at_turn=False, run_looks=True, mail_check=True, props="123"):
    """`token`: a cancel ends the waits (otherwise End is only a message in the queue).
    `top_check`: the loop looks at the cancel before it takes a message. `clear_at_turn`: the
    cancel is cleared as a turn starts. `run_looks`: `Session::run` looks at the cancel.
    `mail_check`: the mail is decided by the cancel (otherwise a reply is mailed whatever cut
    the turn). `props`: the properties checked."""
    # state: time, pc, since, queue, cancel set, End's time, the agent (answers its open,
    #        answers its turns, ends at EOF), agent alive, the turn was cut, recorded,
    #        PC2 broken, PC3 broken, messages sent
    init = (0, "choose", 0, ("S",), False, None, None, True, False, False, False, False, 1)

    def job(st):
        t, pc, since, q, tok, end, ag, alive, cut, rec, bad2, bad3, says = st
        opens, answers, eof = ag if ag else (False, False, False)
        looks = token and tok

        def go(label, pc2, **k):
            v = dict(t=t, pc=pc2, since=t, q=q, tok=tok, end=end, ag=ag, alive=alive, cut=cut, rec=rec, bad2=bad2, bad3=bad3, says=says)
            v.update(k)
            return (label, tuple(v[x] for x in ("t", "pc", "since", "q", "tok", "end", "ag", "alive", "cut", "rec", "bad2", "bad3", "says")))

        if pc == "open":
            if looks:
                return go("J: the open is cancelled", "openfail")
            if t - since >= BOOT:
                return go("J: the open is late", "openfail")
            return None
        if pc == "openfail":
            # failed_to_open: its input closed, OPENFAIL to end, then stopped.
            if not alive or t - since >= OPENFAIL:
                return go("J: the agent is stopped (nothing recorded)", "stopped", alive=False)
            return None
        if pc == "run":
            if run_looks and looks:
                return go("J: the wait for the launch is cancelled; close", "close")
            if t - since >= RUNWAIT:
                return go("J: no launch found; close", "close")
            return None
        if pc == "idle":
            if top_check and looks:
                return go("J: ended by the starter: drop what waits; close", "close")
            if not q:
                return None
            head, rest = q[0], q[1:]
            if head == "E":
                return go("J: End taken; close", "close", q=rest)
            # A prompt goes to the agent.
            return go("J: a message taken: the prompt is sent", "turn", q=rest, tok=False if clear_at_turn else tok, bad2=bad2 or end is not None)
        if pc == "turn":
            if looks:
                return go("J: the turn is cut", "decide", cut=True)
            if t - since >= TURN:
                return go("J: the turn is late", "decide", cut=False)
            return None
        if pc == "decide":
            if mail_check and token and tok:
                return go("J: ended by the starter: nothing mailed; close", "close")
            label = "J: the reply is mailed"
            nxt = "close" if cut else "idle"
            return go(label, nxt, bad3=bad3 or cut, cut=False)
        if pc == "close":
            if not alive:
                return go("J: the agent ended by itself: wait for its group", "gone")
            if t - since >= GRACE:
                return go("J: the grace is over: stop the group", "gone", alive=False)
            return None
        if pc == "gone":
            return go("J: the group is gone: record", "record")
        if pc == "record":
            if t - since >= REC:
                return go("J: the end is recorded", "closed", rec=True)
            return None
        return None

    def actions(st):
        t, pc, since, q, tok, end, ag, alive, cut, rec, bad2, bad3, says = st
        if pc == "choose":
            out = []
            for opens in (True, False):
                for answers in (True, False):
                    for eof in (True, False):
                        out.append((f"agent opens={opens} answers={answers} eof={eof}", (t, "open", t, q, tok, end, (opens, answers, eof), alive, cut, rec, bad2, bad3, says)))
            return out
        opens, answers, eof = ag
        out = []
        if end is None and t <= LATEST:
            out.append(("S: End (the cancel is set, End queued)", (t, pc, since, q + ("E",), token, t, ag, alive, cut, rec, bad2, bad3, says)))
            if says < SAYS:
                out.append(("S: another message", (t, pc, since, q + ("S",), tok, end, ag, alive, cut, rec, bad2, bad3, says + 1)))
        if pc == "open" and opens:
            out.append(("A: the open is answered", (t, "run", t, q, tok, end, ag, alive, cut, rec, bad2, bad3, says)))
        if pc == "run":
            out.append(("L: the launch is found", (t, "idle", t, q, tok, end, ag, alive, cut, rec, bad2, bad3, says)))
        if pc == "turn" and answers:
            out.append(("A: the turn is answered", (t, "decide", t, q, tok, end, ag, alive, False, rec, bad2, bad3, says)))
        if alive and eof and pc in ("openfail", "close"):
            out.append(("A: the agent ends at EOF", (t, pc, since, q, tok, end, ag, False, cut, rec, bad2, bad3, says)))
        j = job(st)
        if j:
            out.append(j)
        if not j and pc not in ("closed", "stopped") and t <= LATEST + BOOT + RUNWAIT + TURN + BOUND + 2:
            out.append(("time passes", (t + 1, pc, since, q, tok, end, ag, alive, cut, rec, bad2, bad3, says)))
        return out

    def invariant(st):
        t, pc, since, q, tok, end, ag, alive, cut, rec, bad2, bad3, says = st
        if "1" in props and end is not None and pc not in ("closed", "stopped") and t - end > BOUND:
            return "PC1: the peer was not stopped and recorded within the bound after the End"
        if "2" in props and bad2:
            return "PC2: a prompt was sent to the agent after the End"
        if "3" in props and bad3:
            return "PC3: a turn the End cut was mailed as the peer's answer"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("PC1 stopped and recorded within the bound; PC2 no prompt after End; PC3 a cut turn is never mailed")
    ok &= not report("variant: before (End only between turns) (expect PC1)", check(*model(token=False, props="1")))
    ok &= not report("variant: no look at the top of the loop (expect PC2)", check(*model(top_check=False)))
    ok &= not report("variant: a cancel per turn, cleared as a turn starts (expect PC1)", check(*model(top_check=False, clear_at_turn=True, props="1")))
    ok &= not report("variant: Session::run looks only at the interrupt (expect PC1)", check(*model(run_looks=False)))
    ok &= not report("variant: the reply mailed whatever cut the turn (expect PC3)", check(*model(mail_check=False)))
    ok &= report("the cancel token, the look at the top of the loop, one mail decision", check(*model()))
    sys.exit(0 if ok else 1)
