"""S5: a turn whose outcome is unknown is not sent again, and nothing follows it
(src/ask.rs Session::turn and ask_with_gate; src/mcp.rs PeerJob::drive_inner; src/talk.rs
speak, which asks Session::failed()).

The driver writes a task to the agent's input (one write) and reads its output until the
turn's result or the deadline. At the deadline the outcome is unknown: the agent may still
be doing the task, and may finish it after the driver gave up. The code then marks the
session failed (`self.failed |= error.is_some()`): `turn` refuses every later task
without writing it, and the loops (`ask_with_gate`, the peer's) break.
Tasks: T1, T2 (two turns of one launch).

Invariants: no task is written twice; no task is written after a turn whose outcome is
unknown (policy §3: unknown outcomes are not sent again; retrying is a person's explicit
step after the log shows the end).
Known-bad variants (one-line mutations): `retry` sends a timed-out task once more;
`no_guard` drops the `failed` check (the next task goes to an agent that may still be busy
with the last).
"""
import sys
import os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

TASKS = ("T1", "T2")


def model(retry=False, no_guard=False):
    # state: (driver pc, task index, failed, written(tuple), unknown_since(bool), agent queue, agent done, retried)
    init = ("send", 0, False, (), False, (), (), False)

    def actions(s):
        pc, i, failed, written, unknown, queue, done, retried = s
        out = []
        # The agent works through what was written, at its own pace (also after a deadline).
        if queue:
            out.append((f"agent: does {queue[0]}", (pc, i, failed, written, unknown, queue[1:], done + (queue[0],), retried)))
        if pc == "send":
            if i >= len(TASKS):
                return out
            t = TASKS[i]
            if failed and not no_guard:
                out.append((f"driver: {t} refused, the session failed", ("end", i, failed, written, unknown, queue, done, retried)))
            else:
                out.append((f"driver: write {t}", ("wait", i, failed, written + (t,), unknown, queue + (t,), done, retried)))
        elif pc == "wait":
            t = TASKS[i]
            if t in done:
                out.append((f"driver: result of {t}", ("send", i + 1, failed, written, unknown, queue, done, retried)))
            out.append((f"driver: deadline for {t}, outcome unknown", ("timedout", i, True, written, True, queue, done, retried)))
        elif pc == "timedout":
            if retry and not retried:
                out.append((f"driver: retry {TASKS[i]}", ("send", i, False, written, unknown, queue, done, True)))
            elif no_guard:
                out.append(("driver: next task", ("send", i + 1, failed, written, unknown, queue, done, retried)))
            else:
                out.append(("driver: break, close", ("end", i, failed, written, unknown, queue, done, retried)))
        return out

    def invariant(s):
        pc, i, failed, written, unknown, queue, done, retried = s
        if len(set(written)) < len(written):
            return f"a task was written twice: {written}"
        # After an unknown outcome nothing more is written: the last write is the unknown one.
        if unknown and pc == "wait":
            return f"{written[-1]} written after an unknown outcome"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("S5 an unknown outcome is not sent again (cpt ask, talk peers)")
    ok &= not report("retry a timed-out turn once (expect a counterexample)", check(*model(retry=True)))
    ok &= not report("no failed guard (expect a counterexample)", check(*model(no_guard=True)))
    ok &= report("as merged", check(*model()))
    sys.exit(0 if ok else 1)
