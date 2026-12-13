"""A session's question that decides an issue: only the person's answer is recorded, over the
decision the person was shown, and the asker always learns what came of it.

Code: src/queue.rs `decides`, `put_decides`, `answer`, `record_decision`, `answer_text`;
src/mcp.rs `ask_person`, `ask_answers`, `untold_answers`; crates/cpt-services/src/queue.rs
`Question::reply_scope`, `answer_candidate`
Property: a decision recorded from an answer is the person's at the terminal (D1); it replaces
exactly the decision that stood when the question was asked and was shown with it (D2); an
answered deciding question always says whether it was recorded (D3); the asking session is
never told the answer without that (D4)
Result: holds in every reachable state. Known-bad variants give counterexamples: a deciding
question a rule or a channel may answer and no check of who answered (D1); the decision to
replace read when the answer comes instead of when the question was shown (D2: another
decision recorded meanwhile is replaced unseen); the question put first and marked as deciding
in a second step under another lock (D3: answered in between, it decides nothing and says
nothing); the answer told as soon as it is saved (D4, found in review: a session call between
saving the answer and saving what came of it was told the answer alone, and never again)

Steps: the session asks (the question, the issue and the decision that stands, put under the
queue's lock); a person records another decision on the issue meanwhile (`cpt decisions
decide`, once); the person answers at the terminal, a rule's key answers, or a reply on a
channel answers: the answer is saved, then the ledger is written, then what came of it is saved
(two writes of the queue); the session's calls are told answered questions, each once. Recording
goes through the ledger, which refuses a new decision that does not name the one that stands.
Not modelled: the ledger's own policy (oral = false refuses a decision without evidence: that is
told as "not decided"), several questions on one issue (each is checked on its own the same way),
a crash between the two writes (the answer then stays held back from the session; the person
sees it in the queue and the ledger).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

WHO = ("person", "rule", "channel")


def model(person_only=True, check_who=True, replaces_shown=True, atomic=True, hold_back=True):
    # state: (q, shown, current, nxt, recorded, outcome, env_left, told)
    # q: none | put (not marked yet) | marked | saved (answer saved, outcome not yet) | answered;
    # shown/current: event ids (0: none); recorded: ((by, supersedes), ...);
    # outcome: none | recorded | not_decided | silent; told: none | with | without
    init = ("none", 0, 0, 1, (), "none", 1, "none")

    def actions(s):
        q, shown, current, nxt, recorded, outcome, env_left, told = s
        out = []
        if q == "none":
            label = "session: ask, marked under the same lock" if atomic else "session: put the question"
            out.append((label, ("marked" if atomic else "put", current, current, nxt, recorded, outcome, env_left, told)))
        if q == "put":
            out.append(("session: mark it as deciding, later", ("marked", shown, current, nxt, recorded, outcome, env_left, told)))
        if env_left:
            out.append(("person: records another decision on the issue", (q, shown, nxt, nxt + 1, recorded, outcome, env_left - 1, told)))
        if q == "saved":
            out.append(("cpt: saves what came of the answer", ("answered", shown, current, nxt, recorded, outcome, env_left, told)))
        if q in ("saved", "answered") and told == "none" and not (hold_back and q == "saved"):
            out.append(("session: a call is told the answer", (q, shown, current, nxt, recorded, outcome, env_left, "with" if q == "answered" else "without")))
        if q in ("put", "marked"):
            for who in WHO:
                if person_only and q == "marked" and who != "person":
                    continue
                if q == "put":
                    out.append((f"{who}: answers before it is marked", ("answered", shown, current, nxt, recorded, "silent", env_left, told)))
                    continue
                if check_who and who != "person":
                    out.append((f"{who}: answers; not the person: decides nothing", ("saved", shown, current, nxt, recorded, "not_decided", env_left, told)))
                    continue
                supersedes = shown if replaces_shown else current
                if supersedes != current:
                    # The ledger refuses a decision that does not name the one that stands.
                    out.append((f"{who}: answers; the decision changed: not decided", ("saved", shown, current, nxt, recorded, "not_decided", env_left, told)))
                else:
                    rec = recorded + ((who, supersedes),)
                    out.append((f"{who}: answers; recorded over {supersedes}", ("saved", shown, nxt, nxt + 1, rec, "recorded", env_left, told)))
        return out

    def invariant(s):
        q, shown, _, _, recorded, outcome, _, told = s
        if any(by != "person" for by, _ in recorded):
            return "D1: a decision was recorded from an answer that is not the person's"
        if any(sup != shown for _, sup in recorded):
            return "D2: the answer replaced a decision the person was not shown"
        if q == "answered" and outcome not in ("recorded", "not_decided"):
            return "D3: a deciding question was answered and said nothing of the decision"
        if told == "without":
            return "D4: the session was told the answer without whether it decided the issue"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("answer decides: only the person's answer is the decision, over what they were shown")
    ok &= not report("rules and channels answer, no check of who (expect a counterexample)", check(*model(person_only=False, check_who=False)))
    ok &= not report("decision to replace read at answer time (expect a counterexample)", check(*model(replaces_shown=False)))
    ok &= not report("marked in a second step (expect a counterexample)", check(*model(atomic=False)))
    ok &= not report("told as soon as the answer is saved (expect a counterexample)", check(*model(hold_back=False)))
    ok &= report("person only, checked, replaces what was shown, marked with the question, held back", check(*model()))
    ok &= report("not person only, but who is checked", check(*model(person_only=False)))
    sys.exit(0 if ok else 1)
