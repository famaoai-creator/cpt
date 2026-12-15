"""`cpt talk` closes all its members at once: one shared grace, one shared stop, one shared
wait for their groups to be gone, then each end recorded.

Code: src/ask.rs `close_all`, `Session::close`, `CLOSE_GRACE`, `CLOSE_GONE`, `wait_gone`;
  src/stdio_rpc.rs `finish_all`, `Lines::close_input`; src/platform.rs `end_all`;
  src/talk.rs `Talk::close`, `Talk::open`; src/cli/talk.rs `talk_cmd` (listens);
  src/interrupt.rs `listen`, `by`; src/runtime.rs `STOP_GRACE`
Property: an outer runner (a loop past its timeout, a person's Ctrl-C) asks `cpt talk` to end
  (SIGTERM) and kills it STOP_GRACE later. With N members (N up to 4), each an agent that may
  end when its input closes (Claude Code) or not (Codex), and may end when asked or not:
  TC1 when cpt talk ends by a signal, every member's group is empty and every end is
  recorded before the outer kill; TC2 a close that is not interrupted takes at most
  CLOSE_GRACE + CLOSE_GONE + N recordings, whatever N is; TC3 once interrupted, every member
  still running is asked to end (SIGTERM to its group) before it is killed.
Result: holds in every reachable state for N = 1..4 (1,167 / 7,827 / 52,723 / 363,627 states). Before (the members closed one after
  another, each with `Session::close`): two Codex members take two graces (TC2), and once
  interrupted the first member's stop uses up the interrupt's time, so the next ones are
  killed without being asked (TC3). Without the handler, cpt talk dies of the signal and its
  members (each in its own group) run on (TC1). Stated exceptions, not modelled: the
  recordings take the audit lock one after another, so TC1 holds only while
  INTERRUPT + GONE + N x REC < STOP_GRACE (N up to 4 here); a second signal exits at once.

Time is in ticks; cpt talk's steps are urgent (time passes only when it waits). The outer
TERM comes at a time of its choosing, or never (then the turns end at a time of their
choosing and the close is a normal one).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# INTERRUPT_GRACE, CLOSE_GRACE, CLOSE_GONE, one recording, STOP_GRACE; the latest outer TERM
# or end of the turns.
INTERRUPT, GRACE, GONE, REC, STOP = 2, 10, 2, 1, 10
LATEST = 2

# A member: (alive, ends when its input closes, ends when asked, input closed, asked).
RUN, EOF, TERM, CLOSED, ASKED = range(5)


def model(n, shared=True, handler=True, signal=True):
    """`n` members. `shared`: close_all (the fix); otherwise each member in turn, as
    `Session::close` did. `handler`: cpt talk listens. `signal`: an outer TERM may come."""
    # state: time, pc, since (when the step began), the member in turn (sequential), the
    #        interrupt's time, when the close began, the outer TERM's time, killed by the
    #        outer runner, members, a member killed without being asked once interrupted
    init = (0, "choose", 0, 0, None, None, None, False, (), False)

    def put(ms, i, field, v):
        m = list(ms[i])
        m[field] = v
        return ms[:i] + (tuple(m),) + ms[i + 1:]

    def kill(ms, which, by):
        """Kill the members `which` that are alive; note one killed unasked once interrupted."""
        unasked = False
        for i in which:
            if ms[i][RUN]:
                unasked |= by is not None and not ms[i][ASKED]
                ms = put(ms, i, RUN, False)
        return ms, unasked

    def caller(st):
        t, pc, since, k, by, began, term, killed, ms, bad = st
        alive = [i for i in range(n) if ms[i][RUN]]
        if pc == "talk":
            if by is not None:
                return ("T: the turn is interrupted; close", (t, "close", t, 0, by, t, term, killed, ms, bad))
            return None
        if shared:
            if pc == "close":
                for i in range(n):
                    ms = put(ms, i, CLOSED, True)
                return ("T: close every member's input", (t, "grace", t, 0, by, began, term, killed, ms, bad))
            if pc == "grace":
                if not alive:
                    return ("T: every member ended", (t, "gone", t, 0, by, began, term, killed, ms, bad))
                if by is not None or t - since >= GRACE:
                    return ("T: the grace is over (or interrupted): stop the rest", (t, "stop", t, 0, by, began, term, killed, ms, bad))
                return None
            if pc == "stop":
                until = by if by is not None else t
                if t < until:
                    for i in alive:
                        ms = put(ms, i, ASKED, True)
                    return ("T: TERM to every member's group at once", (t, "stopping", t, 0, by, began, term, killed, ms, bad))
                ms, unasked = kill(ms, alive, by)
                return ("T: kill every member left", (t, "gone", t, 0, by, began, term, killed, ms, bad or unasked))
            if pc == "stopping":
                if not alive:
                    return ("T: every member is gone", (t, "gone", t, 0, by, began, term, killed, ms, bad))
                if t >= by:
                    ms, unasked = kill(ms, alive, by)
                    return ("T: the interrupt's time: kill the rest", (t, "gone", t, 0, by, began, term, killed, ms, bad or unasked))
                return None
            if pc == "gone":
                # Killed groups are gone; the wait is shared, whatever N is.
                if not alive or t - since >= GONE:
                    return ("T: the groups are gone: record", (t, "record", t, 0, by, began, term, killed, ms, bad))
                return None
            if pc == "record":
                if t - since >= REC:
                    if k + 1 == n:
                        return ("T: every end recorded; exit", (t, "exited", t, k, by, began, term, killed, ms, bad))
                    return (f"T: member {k}'s end recorded", (t, "record", t, k + 1, by, began, term, killed, ms, bad))
                return None
            return None
        # Before: each member in turn, its own grace, stop, gone wait and recording.
        if pc == "close":
            ms = put(ms, k, CLOSED, True)
            return (f"T: close member {k}'s input", (t, "grace", t, k, by, began, term, killed, ms, bad))
        if pc == "grace":
            if not ms[k][RUN]:
                return (f"T: member {k} ended", (t, "gone", t, k, by, began, term, killed, ms, bad))
            if by is not None or t - since >= GRACE:
                until = by if by is not None else t
                if t < until:
                    ms = put(ms, k, ASKED, True)
                    return (f"T: TERM to member {k}'s group", (t, "stopping", t, k, by, began, term, killed, ms, bad))
                ms, unasked = kill(ms, [k], by)
                return (f"T: kill member {k} at once", (t, "gone", t, k, by, began, term, killed, ms, bad or unasked))
            return None
        if pc == "stopping":
            if not ms[k][RUN]:
                return (f"T: member {k} is gone", (t, "gone", t, k, by, began, term, killed, ms, bad))
            if t >= by:
                ms, unasked = kill(ms, [k], by)
                return (f"T: kill member {k}", (t, "gone", t, k, by, began, term, killed, ms, bad or unasked))
            return None
        if pc == "gone":
            if not ms[k][RUN] or t - since >= GONE:
                return (f"T: member {k}'s group is gone: record", (t, "record", t, k, by, began, term, killed, ms, bad))
            return None
        if pc == "record":
            if t - since >= REC:
                if k + 1 == n:
                    return ("T: every end recorded; exit", (t, "exited", t, k, by, began, term, killed, ms, bad))
                return (f"T: member {k}'s end recorded; next", (t, "close", t, k + 1, by, began, term, killed, ms, bad))
            return None
        return None

    def actions(st):
        t, pc, since, k, by, began, term, killed, ms, bad = st
        if pc == "choose":
            # Every mix of members: ends on its input closing or not, on TERM or not.
            out = []
            for kinds in range(4 ** n):
                ms = tuple((True, bool(kinds >> (2 * i) & 1), bool(kinds >> (2 * i + 1) & 1), False, False) for i in range(n))
                out.append((f"members {kinds}", (t, "talk", t, 0, by, began, term, killed, ms, bad)))
            return out
        if pc in ("exited", "dead"):
            return []
        out = []
        if signal and term is None and t <= LATEST:
            if handler:
                out.append(("O: TERM to cpt talk", (t, pc, since, k, by if by is not None else t + INTERRUPT, began, t, killed, ms, bad)))
            else:
                out.append(("O: TERM to cpt talk (it dies of it)", (t, "dead", since, k, by, began, t, killed, ms, bad)))
        if term is not None and t >= term + STOP:
            out.append(("O: KILL cpt talk", (t, "dead", since, k, by, began, term, True, ms, bad)))
        if pc == "talk" and by is None and t <= LATEST:
            out.append(("T: the turns end; close", (t, "close", t, 0, by, t, term, killed, ms, bad)))
        c = caller(st)
        if c:
            out.append(c)
        for i, m in enumerate(ms):
            if m[RUN] and ((m[CLOSED] and m[EOF]) or (m[ASKED] and m[TERM])):
                out.append((f"M: member {i} ends", (t, pc, since, k, by, began, term, killed, put(ms, i, RUN, False), bad)))
        if not c and t <= LATEST + STOP + n * (GRACE + GONE + REC) + 2:
            out.append(("time passes", (t + 1, pc, since, k, by, began, term, killed, ms, bad)))
        return out

    def invariant(st):
        t, pc, since, k, by, began, term, killed, ms, bad = st
        if killed:
            return "TC1: the outer kill came before cpt talk had stopped its members and recorded their ends"
        if pc in ("exited", "dead") and any(m[RUN] for m in ms):
            return "TC1: cpt talk ended and left a member's group running"
        if bad:
            return "TC3: once interrupted, a member was killed without being asked to end"
        if by is None and began is not None and pc != "exited" and t - began > GRACE + GONE + n * REC:
            return "TC2: a normal close took longer than one grace, one gone wait and the recordings"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("TC1 members stopped and recorded before the outer kill; TC2 one grace whatever N; TC3 asked before killed")
    ok &= not report("variant: no handler (expect TC1)", check(*model(2, handler=False)))
    ok &= not report("variant: members closed one after another, N = 2 (expect TC3)", check(*model(2, shared=False)))
    ok &= not report("variant: one after another, no signal, N = 2 (expect TC2)", check(*model(2, shared=False, signal=False)))
    for n in range(1, 5):
        ok &= report(f"close_all: shared grace, stop and gone wait, N = {n}", check(*model(n)))
    sys.exit(0 if ok else 1)
