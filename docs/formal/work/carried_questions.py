"""What is on record about a work goes to the agents that work on it, review it or judge it;
a question that carries another compartment's information does not.

Code: src/on_record.rs `of_work`, `for_next_task`, `of_matter`, `entries`, `Record::text`;
src/handoff.rs `hand_one`, `review`; src/orchestrate.rs `run` (plan, step, direct);
src/act.rs `key_task`; src/queue.rs `carries` (put by `ask_person`)
Property: another compartment's information never reaches a session whose origin does not
record that compartment: a `carries` question and its answer are told to no task, reviewer or
key, only that such a question exists and where to read it (C1); a queue that cannot be read
stops no agent's task, which says so (C2); a rule's keys never judge without the record: they
refuse (C3)
Result: holds in all reachable states. The code before (PR 132: every question and answer
told, whatever `carries` says) breaks C1: a session reads company-c, asks with it, the person
answers, and the next task, the reviewer, a step or the keys are told the text. The code before
also broke C2: an unreadable queue stopped every handoff. A mutation where the keys are told
"could not be read" instead of refusing breaks C3

One work of compartment B. Its first session S may read compartment C (its origin then records
C) and asks the person once; the question carries C's information when S read C (as
`ask_person` decides from the origin). The person answers at the terminal. Once, at any time,
the queue file becomes unreadable. Each receiver builds its task once, in any order, from the
record as it is then: the next task, the reviewer, the planner, a step, the directing planner
(none of which read C) and a rule's keys.
Not modelled: the person's notes and moves (they are B's own); what the terminal shows.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

RECEIVERS = ("next", "reviewer", "planner", "step", "direct", "keys")


def model(variant="fixed"):
    """variant: "fixed"; "no_carries" (every question told: PR 132); "queue_stops" (an
    unreadable queue stops the task: PR 132); "keys_told_unread" (the keys judge without it)."""
    # state: (S read C, question: None or (carries, answered), queue readable,
    #         told: frozenset of (receiver, what), stopped: frozenset of receivers)
    init = (False, None, True, frozenset(), frozenset())

    def actions(s):
        read_c, q, readable, told, stopped = s
        out = []
        if not read_c and q is None:
            out.append(("S reads compartment C", (True, q, readable, told, stopped)))
        if q is None:
            out.append(("S asks the person", (read_c, (read_c, False), readable, told, stopped)))
        elif not q[1]:
            out.append(("the person answers at the terminal", (read_c, (q[0], True), readable, told, stopped)))
        if readable:
            out.append(("the queue becomes unreadable", (read_c, q, False, told, stopped)))
        done = {r for r, _ in told} | stopped
        for r in RECEIVERS:
            if r in done:
                continue
            if not readable:
                if r == "keys" and variant != "keys_told_unread":
                    out.append((f"{r}: refuse, the record cannot be read", (read_c, q, readable, told, stopped | {r})))
                elif variant == "queue_stops" and r != "keys":
                    out.append((f"{r}: the handoff stops", (read_c, q, readable, told, stopped | {r})))
                else:
                    out.append((f"{r}: told the questions could not be read", (read_c, q, readable, told | {(r, "unread")}, stopped)))
            elif q is None:
                out.append((f"{r}: told nothing on record", (read_c, q, readable, told | {(r, "nothing")}, stopped)))
            elif q[0] and variant != "no_carries":
                out.append((f"{r}: told a carried question exists (cpt queue)", (read_c, q, readable, told | {(r, "exists")}, stopped)))
            else:
                what = "text of C" if q[0] else "text"
                out.append((f"{r}: told the question and answer", (read_c, q, readable, told | {(r, what)}, stopped)))
        return out

    def invariant(s):
        read_c, q, readable, told, stopped = s
        # None of the receivers read C: their origin does not record it.
        if any(what == "text of C" for _, what in told):
            return "C1: C's information reached a session whose origin does not record C"
        if any(r != "keys" for r in stopped):
            return "C2: an unreadable queue stopped an agent's task"
        if ("keys", "unread") in told:
            return "C3: the keys judged without the record"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("carried questions stay out of tasks; an unreadable queue stops only the keys")
    ok &= not report("before: every question told (expect C1)", check(*model("no_carries")))
    ok &= not report("before: an unreadable queue stops the task (expect C2)", check(*model("queue_stops")))
    ok &= not report("the keys told it could not be read (expect C3)", check(*model("keys_told_unread")))
    ok &= report("as fixed: C1, C2, C3", check(*model("fixed")))
    sys.exit(0 if ok else 1)
