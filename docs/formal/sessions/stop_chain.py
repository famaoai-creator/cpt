"""A stop passed down the chain: an outer runner, then `cpt ask`, then the agent's group.

Code: src/interrupt.rs `listen`, `by`, `INTERRUPT_GRACE`; src/stdio_rpc.rs `Lines::next`,
  `Lines::stop`; src/platform.rs `end`, `wait_until`; src/ask.rs `Session::close`,
  `CLOSE_GONE`; src/runtime.rs `STOP_GRACE`, `run_bounded`; src/loops.rs `launch`;
  src/bin/cpt-eval.rs `launch`; src/main.rs `main` (exit 130)
Property: the outer runner (a loop past its timeout, cpt-eval past a scenario's limit, or a
  person's Ctrl-C) asks `cpt ask`'s group to end (SIGTERM), gives it STOP_GRACE, then kills
  it. When `cpt ask` ends by a catchable signal, the agent's group is empty (S1), and `cpt
  ask` has ended (stopped its agent, waited for its group to be gone, recorded the end)
  before the outer kill (S2). A command that execs (`cpt run`) does not listen, so the
  program it becomes gets the signal (S1 for it: the signal is never lost).
Result: holds in every reachable state. Without the handler, `cpt ask` dies of the signal
  and leaves its agent running (S1). With the outer grace no longer than the interrupt's,
  the outer kill comes while `cpt ask` still waits for the group or records (S2). Looked at
  only before the agent starts, a signal between that check and the start is seen only at
  the turn's deadline, after the outer kill (S2). Listening in every command, a signal that
  `cpt run` takes just before it execs is lost: the agent runs on (S1). Under a wrapper
  script that heads the outer group and ends at once on the TERM, killing the group as soon
  as the wrapper is reaped kills `cpt ask` before it has stopped its agent (S2); the outer
  `platform::end` gives the rest of the group the whole grace.
  Stated exceptions, not modelled: a second signal exits 130 at once (what is left is
  left), and SIGKILL is never seen.

Time is in ticks (a tick is one slice of a wait); `cpt ask`'s steps are urgent. The outer
runner sends its TERM at a time of its choosing, and kills at that time plus its grace. The
agent and the helper it started may end once asked, or not; the helper may end on its own.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# INTERRUPT_GRACE, CLOSE_GONE, the recording, STOP_GRACE; the latest outer TERM; the turn's
# deadline (far past the outer kill).
INTERRUPT, GONE, REC, STOP = 2, 2, 1, 10
LATEST_TERM, TURN = 2, 20


def model(handler=True, stop=STOP, loop_check=True, wrapper_at_once=False):
    """`handler`: cpt ask listens. `stop`: the outer runner's grace. `loop_check`: the wait
    looks at the interrupt (otherwise only the check before the agent starts does).
    `wrapper_at_once`: cpt ask runs under a wrapper script that heads the outer group and
    ends at once on the TERM, and the outer runner kills the group as soon as it reaps the
    wrapper (the variant; `platform::end` gives the rest of the group the whole grace)."""
    # state: time, cpt ask's pc, when its step began, the interrupt's time (None before),
    #        agent, helper, asked (TERM to the agent's group), when the outer TERM came,
    #        the outer killed cpt ask
    init = (0, "check", 0, None, "none", "none", False, None, False)

    def caller(st):
        t, pc, since, by, agent, helper, asked, term, killed = st
        group_empty = agent != "run" and helper != "run"
        if pc == "check":
            if by is not None:
                return ("A: interrupted: nothing is started; exit 130", (t, "exited", t, by, agent, helper, asked, term, killed))
            return ("A: not interrupted", (t, "spawn", t, by, agent, helper, asked, term, killed))
        if pc == "spawn":
            return ("A: start the agent (it starts a helper)", (t, "wait", t, by, "run", "run", asked, term, killed))
        if pc == "wait":
            if loop_check and by is not None:
                return ("A: the turn is interrupted; close: TERM to the agent's group", (t, "stopping", t, by, agent, helper, True, term, killed))
            if t >= TURN:
                return ("A: the turn's deadline", (t, "stopping", t, by, agent, helper, True, term, killed))
            return None
        if pc == "stopping":
            until = by if by is not None else since
            if group_empty:
                return ("A: the agent's group is gone", (t, "gone", t, by, agent, helper, asked, term, killed))
            # Reaped in the grace or not, what is left of the group has until the time.
            if t >= until:
                return ("A: the interrupt's time: kill the group", (t, "gone", t, by, "gone", "gone", asked, term, killed))
            return None
        if pc == "gone":
            if group_empty or t - since >= GONE:
                return ("A: the group is gone; record the end", (t, "record", t, by, agent, helper, asked, term, killed))
            return None
        if pc == "record":
            if t - since >= REC:
                return ("A: recorded; exit 130", (t, "exited", t, by, agent, helper, asked, term, killed))
            return None
        return None

    def actions(st):
        t, pc, since, by, agent, helper, asked, term, killed = st
        out = []
        if pc in ("exited", "dead"):
            return out
        if term is None and t <= LATEST_TERM:
            if handler:
                out.append(("O: TERM to cpt ask's group (the handler sets the interrupt's time)", (t, pc, since, t + INTERRUPT, agent, helper, asked, t, killed)))
            else:
                out.append(("O: TERM to cpt ask's group (it dies of it)", (t, "dead", since, by, agent, helper, asked, t, killed)))
        if term is not None and t >= term + stop:
            out.append(("O: the grace is over: KILL cpt ask's group", (t, "dead", since, by, agent, helper, asked, term, True)))
        if term is not None and wrapper_at_once:
            out.append(("O: the wrapper ended on the TERM and was reaped: KILL its group at once", (t, "dead", since, by, agent, helper, asked, term, True)))
        c = caller(st)
        if c:
            out.append(c)
        if asked and agent == "run":
            out.append(("G: the agent ends when asked", (t, pc, since, by, "gone", helper, asked, term, killed)))
        if helper == "run":
            out.append(("G: the helper ends", (t, pc, since, by, agent, "gone", asked, term, killed)))
        if not c and t <= LATEST_TERM + stop + 1:
            out.append(("time passes", (t + 1, pc, since, by, agent, helper, asked, term, killed)))
        return out

    def invariant(st):
        t, pc, since, by, agent, helper, asked, term, killed = st
        if killed:
            return "S2: the outer kill came before cpt ask had ended"
        if pc in ("exited", "dead") and (agent == "run" or helper == "run"):
            return "S1: cpt ask ended and left the agent's group running"
        return None

    return init, actions, invariant


def exec_model(listens):
    """`cpt run` sets up, then execs the agent (the handler goes with the old image). A
    signal may come at any time. `listens`: it set the handler (the variant)."""
    # state: pc ("setup", "agent", "ended"), a signal came, the handler took it unseen
    init = ("setup", False, False)

    def actions(st):
        pc, sig, lost = st
        out = []
        if pc == "ended":
            return out
        if not sig:
            if pc == "setup" and listens:
                # Nothing in `cpt run` waits and looks at the interrupt.
                out.append(("S: a signal, taken by the handler", (pc, True, True)))
            else:
                out.append(("S: a signal, at its default: the process ends", ("ended", True, lost)))
        if pc == "setup":
            out.append(("R: exec the agent", ("agent", sig, lost)))
        return out

    def invariant(st):
        pc, sig, lost = st
        if lost and pc == "agent":
            return "S1: the signal was lost: the agent runs on"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("S1 the agent's group is empty when cpt ask ends by a signal; S2 cpt ask ends before the outer kill")
    ok &= not report("variant: no handler (expect S1)", check(*model(handler=False)))
    ok &= not report("variant: the outer grace equals the interrupt's (expect S2)", check(*model(stop=INTERRUPT)))
    ok &= not report("variant: looked at only before the agent starts (expect S2)", check(*model(loop_check=False)))
    ok &= not report("variant: a wrapper ends on the TERM and its group is killed at once (expect S2)", check(*model(wrapper_at_once=True)))
    ok &= report("cpt ask listens; looked at in the wait; INTERRUPT + GONE + REC < STOP_GRACE", check(*model()))
    print("S1 a command that execs never loses the signal")
    ok &= not report("variant: cpt run listens too (expect S1)", check(*exec_model(listens=True)))
    ok &= report("cpt run does not listen", check(*exec_model(listens=False)))
    sys.exit(0 if ok else 1)
