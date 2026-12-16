"""A stop passed down the chain: an outer runner, then `cpt ask`, then the agent's group.

Code: src/interrupt.rs `listen`, `by`, `INTERRUPT_GRACE`; src/stdio_rpc.rs `Lines::next`,
  `Lines::stop`; src/platform.rs `end`, `wait_until`; src/ask.rs `Session::close`,
  `close_all`, `peers_of`, `CLOSE_GONE`; src/life.rs `stop_peers`, `group_left`, `wait_gone`, `record_end`; src/runtime.rs `STOP_GRACE`, `run_bounded`;
  src/loops.rs `launch`; src/bin/cpt-eval.rs `launch`; src/main.rs `main` (exit 130);
  src/mcp.rs `PeerJob` (a peer is an `ask::Session` of `cpt mcp`'s, recorded with `peer_of`;
  its `stdio_rpc::Cancel` ends the same waits with `Failure::Cancelled`: peer_cancel.py)
Property: the outer runner (a loop past its timeout, cpt-eval past a scenario's limit, or a
  person's Ctrl-C) asks `cpt ask`'s group to end (SIGTERM), gives it STOP_GRACE, then kills
  it. When `cpt ask` ends by a catchable signal, the agent's group is empty (S1), and `cpt
  ask` has ended (stopped its agent, waited for its group to be gone, recorded the end)
  before the outer kill (S2). A command that execs (`cpt run`) does not listen, so the
  program it becomes gets the signal (S1 for it: the signal is never lost). One level down:
  the agent's `cpt mcp` (in the agent's group) may have started a talk peer. The peer's
  `cpt run` stays in that group until its launch is recorded with `peer_of` = cpt ask's run,
  and only then heads a group of its own. The close looks for the records once the agents'
  groups are gone, not as soon as they were signalled: a signalled group is not yet empty,
  and a run dying in it can finish one last write. When cpt ask's close is over, no
  group of a peer of its run is left (S3), whatever `cpt mcp` did: died of cpt ask's TERM,
  got a second TERM from its agent, or was killed by it first; and cpt ask signals nothing
  but its peers' groups, even once a peer's pid was given to another process (S3P).
Result: holds in every reachable state. Without the handler, `cpt ask` dies of the signal
  and leaves its agent running (S1). With the outer grace no longer than the interrupt's,
  the outer kill comes while `cpt ask` still waits for the group or records (S2). Looked at
  only before the agent starts, a signal between that check and the start is seen only at
  the turn's deadline, after the outer kill (S2). Listening in every command, a signal that
  `cpt run` takes just before it execs is lost: the agent runs on (S1). Under a wrapper
  script that heads the outer group and ends at once on the TERM, killing the group as soon
  as the wrapper is reaped kills `cpt ask` before it has stopped its agent (S2); the outer
  `platform::end` gives the rest of the group the whole grace.
  S3 and S3P hold in every reachable state (555 states; 360 with a late cpt ask) with cpt ask stopping its run's peers by their record
  (TERM to the group while before the interrupt's time, then KILL; only while the recorded
  pid is the peer's, `life::running`, or `life::group_left`), also when cpt ask reaches its close after the
  interrupt's time. Before (only `cpt mcp` ends its peers, at the end of its input), `cpt mcp`
  dies of cpt ask's TERM and the peer runs on (S3). With `cpt mcp` listening and stopping its
  peers itself in a shorter grace (the plan's NESTED_GRACE), a second TERM from its agent, a
  KILL from its agent, or a cpt ask that reaches its stop late leaves the peer running (S3).
  Without the `life::running` guard, a peer that ended and whose pid was reused gets the
  signal meant for it (S3P). If a peer's `cpt run` heads its own group before its start is
  recorded, its record can appear after cpt ask looked and the peer runs on (S3).
  A peer whose own process ended (its input closed, or it died writing to its gone server)
  but left a helper in its group is stopped too (`life::group_left`): a pid is not given to
  a new process while a group has it as its id, so the group is still the peer's. Signalled
  only while its own process runs (`life::running` alone), that group runs on (S3); this
  was an intermittent failure of tests/interrupt.rs on macOS.
  Stated exceptions, not modelled: a second signal exits 130 at once (what is left is
  left), and SIGKILL is never seen. A peer whose whole group ended unrecorded (killed), whose
  pid then went to another process that headed a group and ended leaving some of it, has
  that group taken for its own (`life::group_left`); the model's reuse is of a pid alone.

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


def peer_model(design="fixed", late=False, isolated_start=False, leader_only=False):
    """cpt ask's agent group holds the agent and its `cpt mcp`; `cpt mcp` started one peer.
    Until the peer's start is recorded its `cpt run` is in that same group; the record and
    the move to a group of its own are one step here. `design`: "fixed" (cpt ask stops its
    run's peers by record, guarded by `life::running`), "unguarded" (the same without the
    guard), "before" (only `cpt mcp` ends its peers), "nested" (`cpt mcp` listens and stops
    its peers within NESTED). `late`: cpt ask reaches its stop past the interrupt's time (a
    slow step before). `isolated_start`: the peer's `cpt run` heads its own group before the
    record (the race before the fix). `leader_only`: a peer is signalled only while its own
    process runs (`life::running` alone, before `life::group_left`): a peer that ended and
    left its helper in its group is passed by."""
    NESTED = 1
    LIVE = ("run", "asked", "left", "left_asked")
    by_record = design in ("fixed", "unguarded")
    # state: time, cpt ask's pc, since, the interrupt's time, the outer TERM's time, killed by
    #        the outer runner, cpt mcp ("run", "stopping" since, "dead"), the agent ("run",
    #        "asked", "gone"), the peer ("starting": unrecorded; "unrecorded_gone": ended
    #        before the record; "run", "asked", "gone", "reused": its pid is another
    #        process's; "left", "left_asked": it ended, its helper runs on in its group, which
    #        keeps its pid from being given to another process), a process not cpt's was
    #        signalled,
    #        cpt mcp's stop began
    init = (0, "wait", 0, None, None, False, "run", "run", "starting", False, None)

    def mcp_signal(mcp, mcp_since, t):
        """`cpt mcp` takes a TERM: it dies of it, or (nested) begins its stop, and dies of
        a second one."""
        if mcp == "run" and design == "nested":
            return "stopping", t
        return "dead", mcp_since

    def caller(st):
        t, pc, since, by, term, killed, mcp, agent, peer, hit, ms = st
        starting_in_group = peer == "starting" and not isolated_start
        agent_group = agent != "gone" or mcp != "dead" or starting_in_group
        if pc == "wait":
            if by is not None and (not late or t > by):
                return ("A: interrupted; stop the agent's group", (t, "stop", t, by, term, killed, mcp, agent, peer, hit, ms))
            return None
        if pc == "stop":
            if t < by:
                m, mss = mcp_signal(mcp, ms, t) if mcp != "dead" else (mcp, ms)
                p = "unrecorded_gone" if starting_in_group else peer
                return ("A: TERM to the agent's group (cpt mcp, and an unrecorded peer, in it)",
                        (t, "stopping", t, by, term, killed, m, "asked" if agent == "run" else agent, p, hit, mss))
            p = "unrecorded_gone" if starting_in_group else peer
            return ("A: past the interrupt's time: kill the agent's group", (t, "peers", t, by, term, killed, "dead", "gone", p, hit, ms))
        if pc == "stopping":
            if not agent_group:
                return ("A: the agent's group is gone", (t, "peers", t, by, term, killed, mcp, agent, peer, hit, ms))
            if t >= by:
                p = "unrecorded_gone" if starting_in_group else peer
                return ("A: the interrupt's time: kill the agent's group", (t, "peers", t, by, term, killed, "dead", "gone", p, hit, ms))
            return None
        if pc == "peers":
            if not by_record:
                return ("A: (no look at its peers)", (t, "gone", t, by, term, killed, mcp, agent, peer, hit, ms))
            # Signalled only while its recorded pid is the peer's (unguarded: whatever runs there).
            # Fixed: while its process runs, or its pid is free but its group is left (`group_left`).
            target = peer in ("run", "asked") or (not leader_only and peer in ("left", "left_asked"))
            target = target or (design == "unguarded" and peer == "reused")
            if not target:
                return ("A: no running peer of its run", (t, "gone", t, by, term, killed, mcp, agent, peer, hit, ms))
            if t < by:
                return ("A: TERM to the peer's group, by its record",
                        (t, "peers_wait", t, by, term, killed, mcp, agent, {"run": "asked", "left": "left_asked"}.get(peer, peer), hit or peer == "reused", ms))
            return ("A: kill the peer's group, by its record",
                    (t, "gone", t, by, term, killed, mcp, agent, "gone" if peer != "reused" else peer, hit or peer == "reused", ms))
        if pc == "peers_wait":
            if peer not in LIVE:
                return ("A: the peer's group is gone", (t, "gone", t, by, term, killed, mcp, agent, peer, hit, ms))
            if t >= by:
                return ("A: the interrupt's time: kill the peer's group", (t, "gone", t, by, term, killed, mcp, agent, "gone", hit, ms))
            return None
        if pc == "gone":
            if t - since >= GONE or peer not in LIVE:
                return ("A: the groups are gone; record the ends", (t, "record", t, by, term, killed, mcp, agent, peer, hit, ms))
            return None
        if pc == "record":
            if t - since >= 2 * REC:
                return ("A: recorded; exit 130", (t, "exited", t, by, term, killed, mcp, agent, peer, hit, ms))
            return None
        return None

    def actions(st):
        t, pc, since, by, term, killed, mcp, agent, peer, hit, ms = st
        out = []
        if pc == "exited" or killed:
            return out
        if term is None and t <= LATEST_TERM:
            out.append(("O: TERM to cpt ask", (t, pc, since, t + INTERRUPT, t, killed, mcp, agent, peer, hit, ms)))
        if term is not None and t >= term + STOP:
            out.append(("O: KILL cpt ask's group", (t, pc, since, by, term, True, mcp, agent, peer, hit, ms)))
        c = caller(st)
        if c:
            out.append(c)
        # The agent, asked to end, may TERM its server (a second TERM for it), kill it, or end.
        if agent == "asked" and mcp != "dead":
            m, mss = mcp_signal(mcp, ms, t)
            out.append(("G: the agent sends its server a TERM", (t, pc, since, by, term, killed, m, agent, peer, hit, mss)))
        if agent != "gone" and mcp != "dead":
            out.append(("G: the agent kills its server", (t, pc, since, by, term, killed, "dead", agent, peer, hit, ms)))
        if agent == "asked":
            out.append(("G: the agent ends", (t, pc, since, by, term, killed, mcp, "gone", peer, hit, ms)))
        if mcp == "stopping" and t - ms >= NESTED:
            p = "gone" if peer in LIVE else peer
            out.append(("M: cpt mcp stopped its peer and exits", (t, pc, since, by, term, killed, "dead", agent, p, hit, ms)))
        if peer == "asked":
            out.append(("P: the peer ends when asked", (t, pc, since, by, term, killed, mcp, agent, "gone", hit, ms)))
        if peer == "starting":
            out.append(("P: the peer's start is recorded; it heads its own group", (t, pc, since, by, term, killed, mcp, agent, "run", hit, ms)))
        if peer == "gone":
            out.append(("P: its pid is given to another process", (t, pc, since, by, term, killed, mcp, agent, "reused", hit, ms)))
        if peer == "run" and mcp != "dead":
            out.append(("P: the peer ends by itself", (t, pc, since, by, term, killed, mcp, agent, "gone", hit, ms)))
        # Its input closed, or it died writing to its gone server: its helper runs on.
        if peer in ("run", "asked"):
            out.append(("P: the peer ends and leaves its helper in its group", (t, pc, since, by, term, killed, mcp, agent, "left", hit, ms)))
        if peer in ("left", "left_asked"):
            out.append(("P: the helper ends", (t, pc, since, by, term, killed, mcp, agent, "gone", hit, ms)))
        if not c and t <= LATEST_TERM + STOP + 1:
            out.append(("time passes", (t + 1, pc, since, by, term, killed, mcp, agent, peer, hit, ms)))
        return out

    def invariant(st):
        t, pc, since, by, term, killed, mcp, agent, peer, hit, ms = st
        if killed:
            return "S2: the outer kill came before cpt ask had ended"
        if hit:
            return "S3P: cpt ask signalled a process that is not its peer (a reused pid)"
        if pc == "exited" and peer in ("starting",) + LIVE:
            return "S3: cpt ask's close is over and a peer of its run is left running"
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
    print("S3 no group of a peer of cpt ask's run is left once its close is over; S3P only peers are signalled")
    ok &= not report("variant: only cpt mcp ends its peers (expect S3)", check(*peer_model("before")))
    ok &= not report("variant: cpt mcp listens with a shorter grace (expect S3)", check(*peer_model("nested")))
    ok &= not report("variant: no life::running guard (expect S3P)", check(*peer_model("unguarded")))
    ok &= not report("variant: a peer heads its group before its start is recorded (expect S3)", check(*peer_model(isolated_start=True)))
    ok &= not report("variant: only a peer whose own process runs is signalled (expect S3)", check(*peer_model(leader_only=True)))
    ok &= report("cpt ask stops its run's peers by record", check(*peer_model()))
    ok &= report("the same, cpt ask reaching its stop late", check(*peer_model(late=True)))
    sys.exit(0 if ok else 1)
