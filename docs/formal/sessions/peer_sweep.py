"""The sweep by record stops a talk peer whose starter's launch has ended, politely, and
only that peer.

Code: src/life.rs `sweep`, `stop_orphaned_peers`, `orphaned_peers`, `stop_peers`, `wait_gone`, `record_end`,
  `running`, `group_left`; src/cli/launch.rs (`cpt run` and `cpt sessions` sweep); src/life.rs `close`
  (sweeps first); src/ask.rs `close_all` (the same `stop_peers` for its own peers)
Property: once a sweep has looked at the records after the starter's launch ended (`cpt mcp`
  killed outside `cpt ask`, and its agent gone), the peer's group is empty when the sweep is
  done, and its end is recorded with its reason (P1). A peer is asked to end (SIGTERM) and
  given its time before it is killed (P2). The sweep never signals a process that took the
  peer's pid since: it signals only while the pid's start time is the recorded one (P3). The
  sweep never stops a peer whose starter's launch still runs by the record, though the
  starter's `cpt mcp` is gone (P4: the agent may start another and talk on).
Result: holds in every reachable state. Before, the sweep only marked a launch whose process
  was gone as aborted: the orphaned peer ran on with its authority, and nobody drove it
  (P1). Stopping it at once, as `stop_peers` did with no interrupt, kills a peer that would
  have ended on the TERM (P2); so the sweep gives `stop_peers` a time (the interrupt's
  grace). Without the pid and start time guard, a peer that ended by itself and whose pid
  was given to another process gets the signal (P3). Keyed on `cpt mcp`'s process instead of
  the starter's record, a live starter loses its peer (P4). If the sweep's first pass records
  as aborted a peer that ended by itself (its input closed with its `cpt mcp`) and left a
  helper in its group, as it does any launch whose process is gone, the peer is no longer
  running by the record and its group runs on (P1); the first pass leaves such a peer to the
  stop of the orphans (and to `cpt ask`'s close while its starter runs).
  Not modelled: `cpt ask`'s own close stopping the same peer at the same time (both ask
  first; the end is recorded once, by the first).

The starter's `cpt mcp` may die at any time; the starter's launch may end at any time (its
agent quit; the sweep's first pass marks a launch whose process is gone as aborted). The
peer may end by itself, or leave a helper in its group when it ends (the group keeps its pid
from another process until the helper ends), or end once asked if it takes the TERM; once it
and its group have ended, the system may give its pid to another process. The sweep runs once, at a time of its choosing; the
grace it gives passes at a time of the system's choosing.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(stops=True, grace=True, guard=True, by_record=True, keeps_left=True):
    """`stops`: the sweep stops orphaned peers (before: it does not). `grace`: `stop_peers`
    asks first and waits until the time it is given (the variant: killed at once). `guard`:
    a peer is signalled only while its pid is its process (`life::running`; a peer that
    ended and left a helper in its group is `life::group_left`, the same `stop_peers` as cpt
    ask's, modelled in stop_chain.py). `by_record`: an
    orphan is a peer whose starter's launch has ended by the record (the variant: whose
    starter's `cpt mcp` is gone). `keeps_left`: the sweep's first pass does not record as
    aborted a peer whose process is gone while its group is left (the variant: it does)."""
    # state: mcp alive, starter ("run", "ended"), peer ("run", "left": it ended and its helper
    #        runs on in its group, "gone"), the peer takes the
    #        TERM, its pid reused, sweep pc ("idle", "asked", "done"), the grace is over,
    #        what the sweep saw (the starter ended), killed before its grace, a signal hit
    #        another process, the peer stopped while its starter ran, the end recorded
    inits = [(True, "run", "run", takes, False, "idle", False, False, False, False, False, False) for takes in (True, False)]

    def signal(peer, reused):
        """A signal by the recorded pid: (the peer's state after, whether another process got it)."""
        if peer in ("run", "left"):
            return peer, False
        return "gone", reused and not guard

    def actions(st):
        mcp, starter, peer, takes, reused, pc, over, saw, rude, hit, live_lost, recorded = st
        out = []
        if mcp:
            out.append(("the starter's cpt mcp is killed", (False, starter, peer, takes, reused, pc, over, saw, rude, hit, live_lost, recorded)))
        if starter == "run":
            out.append(("the starter's launch ends (record)", (False, "ended", peer, takes, reused, pc, over, saw, rude, hit, live_lost, recorded)))
        if peer == "run" and pc == "idle":
            out.append(("the peer ends by itself", (mcp, starter, "gone", takes, reused, pc, over, saw, rude, hit, live_lost, recorded)))
            out.append(("the peer ends and leaves its helper in its group", (mcp, starter, "left", takes, reused, pc, over, saw, rude, hit, live_lost, recorded)))
        if peer == "left":
            out.append(("the helper ends", (mcp, starter, "gone", takes, reused, pc, over, saw, rude, hit, live_lost, recorded)))
        if peer == "gone" and not reused:
            out.append(("the system gives the peer's pid to another process", (mcp, starter, peer, takes, True, pc, over, saw, rude, hit, live_lost, recorded)))
        if pc == "idle":
            orphan = (starter == "ended") if by_record else (not mcp)
            if peer == "left" and not keeps_left:
                # The first pass: its process is gone, so it is recorded as aborted; the stop
                # of the orphans no longer sees it running by the record.
                out.append(("S: sweep: the peer's process is gone: aborted", (mcp, starter, peer, takes, reused, "done", over, starter == "ended", rude, hit, live_lost, True)))
            elif not stops or not orphan:
                out.append(("S: sweep: nothing to stop", (mcp, starter, peer, takes, reused, "done", over, starter == "ended", rude, hit, live_lost, recorded)))
            else:
                lost = starter == "run" and peer in ("run", "left")
                live = peer in ("run", "left") or not guard
                if not live:
                    # Not running by pid and start time: nothing is signalled; its end is recorded.
                    out.append(("S: sweep: the orphan is gone; record its end", (mcp, starter, peer, takes, reused, "done", over, True, rude, hit, lost, True)))
                elif grace:
                    _, x = signal(peer, reused)
                    out.append(("S: sweep: TERM to the orphan's group", (mcp, starter, peer, takes, reused, "asked", over, True, rude, hit or x, live_lost or lost, recorded)))
                else:
                    _, x = signal(peer, reused)
                    out.append(
                        (
                            "S: sweep: KILL the orphan's group at once",
                            (mcp, starter, "gone", takes, reused, "done", over, True, rude or (peer in ("run", "left") and takes), hit or x, live_lost or lost, True),
                        )
                    )
        if pc == "asked":
            if peer in ("run", "left") and takes:
                out.append(("the peer takes the TERM and ends", (mcp, starter, "gone", takes, reused, pc, over, saw, rude, hit, live_lost, recorded)))
            if not over:
                out.append(("the grace is over", (mcp, starter, peer, takes, reused, pc, True, saw, rude, hit, live_lost, recorded)))
            if peer == "gone":
                out.append(("S: the group is gone; record its end", (mcp, starter, peer, takes, reused, "done", over, saw, rude, hit, live_lost, True)))
            elif over:
                out.append(("S: the grace is over: KILL the group; record its end", (mcp, starter, "gone", takes, reused, "done", over, saw, rude, hit, live_lost, True)))
        return out

    def invariant(st):
        mcp, starter, peer, takes, reused, pc, over, saw, rude, hit, live_lost, recorded = st
        if pc == "done" and saw and (peer in ("run", "left") or not recorded):
            return "P1: the sweep saw the starter ended and left its peer running or unrecorded"
        if rude:
            return "P2: a peer that would take the TERM was killed without its grace"
        if hit:
            return "P3: a signal for the peer hit the process that took its pid"
        if live_lost:
            return "P4: the sweep stopped a peer whose starter still runs"
        return None

    return inits, actions, invariant


def run(name, expect_ok, **kw):
    inits, actions, invariant = model(**kw)
    ok = all([report(f"{name} (the peer {'takes' if init[3] else 'ignores'} the TERM)", check(init, actions, invariant)) for init in inits])
    return ok if expect_ok else not ok


if __name__ == "__main__":
    good = True
    print("P1-P4 an orphaned talk peer is stopped by the sweep, politely, and only it")
    good &= run("the sweep: by the starter's record, TERM and the grace, guarded by the start time", True)
    good &= not run("before: the sweep stops nothing (expect P1)", True, stops=False)
    good &= not run("variant: killed at once (expect P2)", True, grace=False)
    good &= not run("variant: no pid guard (expect P3)", True, guard=False)
    good &= not run("variant: keyed on cpt mcp's process (expect P4)", True, by_record=False)
    good &= not run("variant: the first pass aborts a peer that left its helper (expect P1)", True, keeps_left=False)
    sys.exit(0 if good else 1)
