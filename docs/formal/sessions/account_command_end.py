"""How the sweep records a launch whose process is gone: a session, or an account command.

Code: src/cli/launch.rs `run_cmd` (`account_command` in the start record); src/life.rs `sweep`;
  the adapter's `Describe::account_commands`
Property: an account command (`cpt run -- auth login`) that is over is never recorded as
  aborted (A1); a session that died without its SessionEnd is never recorded as ended, also
  when it died before any hook of its ran (A2); nothing is recorded of a launch whose process
  still runs (A3).
Result: holds in every reachable state. Before, every launch with no SessionEnd was recorded as
  aborted, so each sign-in read as a crash and the next launch warned of it (A1). Taking "no
  hook ever ran" for "no session" repairs A1 and breaks A2: a session that dies at its start
  reads as one that ended well. What the launch was is therefore recorded from its arguments,
  before the program starts.

The agent may run its first hook, and may die at any time; a session may end by its SessionEnd
(recorded as pending until its process is gone, as in session_outside_tree.py). The sweep runs
at any time and any number of times. Not modelled: a reused pid (s2_pid_bookkeeping.py), talk
peers (peer_sweep.py), and an adapter that names a command that does start a session: cpt
takes subcommand names only, and the adapter's word for the rest.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(design):
    """`design`: how the sweep knows an account command: "never" (before), "no-hook" (no hook
    of the launch ran) or "declared" (its start record says so)."""
    # state: kind, process alive, a hook ran, SessionEnd pending, recorded
    init = (None, False, False, False, None)

    def actions(s):
        kind, alive, hooked, pending, recorded = s
        if kind is None:
            return [(f"cpt run starts: {k}", (k, True, False, False, None)) for k in ("session", "account")]
        out = []
        if alive:
            out.append(("the process is gone", (kind, False, hooked, pending, recorded)))
            if kind == "session" and not hooked:
                out.append(("its first hook runs", (kind, alive, True, pending, recorded)))
            if kind == "session" and hooked and not pending:
                out.append(("SessionEnd", (kind, alive, hooked, True, recorded)))
        elif recorded is None:
            account = {"never": False, "no-hook": not hooked, "declared": kind == "account"}[design]
            how = "ended" if pending or account else "aborted"
            out.append((f"sweep: {how}", (kind, alive, hooked, pending, how)))
        return out

    def invariant(s):
        kind, alive, _, pending, recorded = s
        if kind == "account" and recorded == "aborted":
            return "A1: a finished account command is recorded as aborted"
        if kind == "session" and recorded == "ended" and not pending:
            return "A2: a session that died is recorded as ended"
        if alive and recorded:
            return "A3: recorded while its process runs"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("How a launch whose process is gone is recorded")
    ok &= not report("every launch is a session (before; expect a counterexample)", check(*model("never")))
    ok &= not report("no hook ran, so no session (expect a counterexample)", check(*model("no-hook")))
    ok &= report("the launch records that it is an account command", check(*model("declared")))
    sys.exit(0 if ok else 1)
