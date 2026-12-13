"""What the person said about a work reaches its agents, and only the person's words are given as theirs.

Code: crates/cpt-work/src/said.rs `of_work`, src/heard.rs `of_work`, `text`, src/queue.rs `answer`,
`put_deciding`, `record_answer_as_decision`, src/handoff.rs `hand_one`, `review`
Property: a note given to an agent as the person's was written by the person (I1); a question
given with a work is of that work's compartment and of a launch of that work (I2); every answer
to a question of the work is given, so "nothing on record" means nothing (I3); the ledger holds a
decision for a question exactly when its asker marked it as deciding an issue and a person
answered it (I4)
Result: holds in every reachable state. The code before (the next task carried only the
reviewer's last note) breaks I3. Taking every note of a row whose `by` is a person breaks I1
(the delivery cpt records after a turn a person started is written with that person's `by`; found
while writing this change and fixed with the list of deciding events). Not filtering the
questions by compartment breaks I2. Recording every answer, a rule's key's too, breaks I4

Rows of the work: a person's rework note (by person, the person's words); the delivery cpt
records after a turn a person started (by person, cpt's words); a rule's rework (by policy, the
reviewer's words). Questions: asked by this work's launch in its compartment (marked as deciding
an issue or not), by a launch of another work, or carrying this launch's id in another
compartment. Each open question may be answered by the person or by a rule's key. The agents'
view is computed from the state by the variant of the code; the ledger is written on answer.

Not modelled: the bounds on how many notes and questions are given (they say how many were left
out); a matter's moves (read as the verdicts are: their `by` and their event); a question that
cannot be recorded in the ledger (its answer stands, and the person is told).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ROWS = 3
QUESTIONS = 3

# A row: (event, by, author). A question: (compartment, run, marked, answered_by or None).
ROW_KINDS = [
    ("verdict", "person", "person"),
    ("deliver", "person", "cpt"),
    ("verdict", "policy", "rule"),
]
QUESTION_KINDS = [("b", "mine", True), ("b", "mine", False), ("b", "other", False), ("a", "mine", False)]


def given(code, rows, questions):
    """What the agents are given: (notes as the person's, questions with the work)."""
    if code == "before":
        return (), ()
    if code == "every_person_row":
        notes = tuple(r for r in rows if r[1] == "person")
    else:
        notes = tuple(r for r in rows if r[1] == "person" and r[0] in ("verdict", "rounds", "retract"))
    if code == "any_compartment":
        qs = tuple(q for q in questions if q[1] == "mine")
    else:
        qs = tuple(q for q in questions if q[0] == "b" and q[1] == "mine")
    return notes, qs


def model(code="now"):
    # state: (rows, questions, ledger) with ledger a tuple of question indexes recorded.
    init = ((), (), ())

    def actions(s):
        rows, questions, ledger = s
        out = []
        if len(rows) < ROWS:
            for r in ROW_KINDS:
                out.append((f"row {r[0]} by {r[1]} ({r[2]}'s words)", (rows + (r,), questions, ledger)))
        if len(questions) < QUESTIONS:
            for c, run, marked in QUESTION_KINDS:
                q = (c, run, marked, None)
                out.append((f"asked in {c} by launch {run}{' (decides an issue)' if marked else ''}", (rows, questions + (q,), ledger)))
        for i, q in enumerate(questions):
            if q[3] is not None:
                continue
            for who in ("person", "rule"):
                qs = questions[:i] + ((q[0], q[1], q[2], who),) + questions[i + 1:]
                records = q[2] and (who == "person" or code == "ledger_any_answer")
                out.append((f"q{i + 1} answered by {who}", (rows, qs, ledger + ((i,) if records else ()))))
        return out

    def invariant(s):
        rows, questions, ledger = s
        notes, qs = given(code, rows, questions)
        if any(n[2] != "person" for n in notes):
            return "I1: words not the person's were given as the person's"
        if any(q[0] != "b" or q[1] != "mine" for q in qs):
            return "I2: a question of another compartment or another work was given with the work"
        for q in questions:
            if q[0] == "b" and q[1] == "mine" and q[3] is not None and q not in qs:
                return "I3: an answer to a question of the work was not given"
        for i, q in enumerate(questions):
            should = q[2] and q[3] == "person"
            if should != (i in ledger):
                return "I4: the ledger and the person's answers to marked questions differ"
        return None

    return init, actions, invariant


def only(m, tag):
    init, actions, invariant = m
    return init, actions, lambda s: (lambda w: w if w and w.startswith(tag) else None)(invariant(s))


if __name__ == "__main__":
    ok = True
    print("person said: the person's answers and notes reach the work's agents")
    ok &= not report("before: only the last reviewer's note (expect I3)", check(*only(model("before"), "I3")))
    ok &= not report("every row a person's command wrote (expect I1)", check(*only(model("every_person_row"), "I1")))
    ok &= not report("questions of any compartment (expect I2)", check(*only(model("any_compartment"), "I2")))
    ok &= not report("every answer to a marked question recorded (expect I4)", check(*only(model("ledger_any_answer"), "I4")))
    ok &= report("now", check(*model("now")))
    sys.exit(0 if ok else 1)
