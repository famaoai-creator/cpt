"""F12 cpt-desk answers the person's words on a channel (projects/desk/src/main.rs: wake,
hear, tell_origins), and, the same way without the envelope, what they said on a screen
(answer_asks: the answer is a line of the conversation instead of an envelope).

One message cpt took from a channel. Two desk processes may run hear at once (a lane that
ran out while a tick was still at it). Each claims the message (new -> answering), runs the
coordinator's turn, writes the answer as an envelope (cpt send), and marks it answered.
The turn may fail (back to new, attempts + 1; failed at the third, told to the person). A
process may be killed at any point; a message left answering past HEARD_CUT is failed and
told, never answered again.

Invariants: at most one envelope for the message; the person is told at most once; a
failed message was told; an answered message has its envelope.

Known-bad variants: a claim without `AND status = 'new'` (two processes answer it: two
envelopes), a sweep that puts a cut-off message back to new (answered again), and marking a
message answered after the sweep failed it (the person was told otherwise).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ATTEMPTS = 3
P = 2  # processes


def model(claim_checks_new=True, sweep_requeues=False, marks_only_answering=True):
    # (status, attempts, envelopes, told, procs) ; proc: idle | claimed | answered_turn | sent | dead
    init = ("new", 0, 0, 0, ("idle",) * P)

    def actions(s):
        status, attempts, env, told, procs = s
        out = []
        for i, p in enumerate(procs):
            def at(q, i=i):
                return procs[:i] + (q,) + procs[i + 1:]
            if p == "idle" and (status == "new" or (not claim_checks_new and status in ("new", "answering"))):
                out.append((f"p{i} claims", ("answering", attempts, env, told, at("claimed"))))
            if p == "claimed":
                gone = attempts + 1 >= ATTEMPTS
                if status == "answering":
                    out.append((f"p{i} turn fails", ("failed" if gone else "new", attempts + 1, env, told + (1 if gone else 0), at("idle"))))
                out.append((f"p{i} turn answers", (status, attempts, env, told, at("answered_turn"))))
            if p == "answered_turn":
                out.append((f"p{i} sends", (status, attempts, env + 1, told, at("sent"))))
            if p == "sent":
                # UPDATE ... WHERE status = 'answering': a message the sweep failed meanwhile
                # stays failed (its answer went late; the person was told it did not).
                if status == "answering" or not marks_only_answering:
                    out.append((f"p{i} marks answered", ("answered", attempts, env, told, at("done"))))
                else:
                    out.append((f"p{i} finds it swept", (status, attempts, env, told, at("done"))))
            if p in ("claimed", "answered_turn", "sent"):
                out.append((f"p{i} is killed", (status, attempts, env, told, at("dead"))))
        # The sweep: a message answering past the cut (by time: its process may be dead, or
        # only slow).
        if status == "answering":
            if sweep_requeues:
                out.append(("sweep puts it back", ("new", attempts, env, told, tuple("idle" if p == "dead" else p for p in procs))))
            else:
                out.append(("sweep fails it and tells", ("failed", attempts, env, told + 1, procs)))
        # A killed process's place is taken by a new tick.
        for i, p in enumerate(procs):
            if p in ("dead", "done"):
                out.append((f"p{i} restarts", (status, attempts, env, told, procs[:i] + ("idle",) + procs[i + 1:])))
        return out

    def invariant(s):
        status, attempts, env, told, procs = s
        if env > 1:
            return f"{env} envelopes for one message"
        if told > 1:
            return f"the person told {told} times"
        if status == "failed" and told != 1:
            return "failed without telling the person"
        if status == "answered" and env != 1:
            return "answered without its envelope"
        if status == "answered" and told:
            return "the person was told it failed, and it says answered"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("F12 cpt-desk answers words on a channel: once, and a failure is told once")
    ok = True
    ok &= not report("claim without status = 'new' (expect a counterexample)", check(*model(claim_checks_new=False)))
    ok &= not report("sweep puts a cut-off message back (expect a counterexample)", check(*model(sweep_requeues=True)))
    ok &= not report("marked answered after the sweep failed it (expect a counterexample)", check(*model(marks_only_answering=False)))
    ok &= report("hear as in cpt-desk", check(*model()))
    sys.exit(0 if ok else 1)
