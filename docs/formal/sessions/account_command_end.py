"""How the sweep records a launch whose process is gone: a session, or an account command,
and which launches wait for the look at the compartment's files.

Code: src/cli/launch.rs `run_cmd` (`account_command` in the start record; the look before it);
  src/life.rs `sweep`; src/diff.rs `baseline`, `settle`; the adapter's
  `Describe::account_commands`
Property: an account command (`cpt run -- auth login`) that is over is never recorded as
  aborted (A1); a session that died without its SessionEnd is never recorded as ended, also
  when it died before any hook of its ran (A2); nothing is recorded of a launch whose process
  still runs (A3); the sweep can settle every launch whose process is gone (A4: one it cannot
  settle stops every later launch of the compartment); a session never starts without the
  look (A5: what its shell writes could not be told); an account command that carries nothing
  in does not wait for it (A6).
Result: holds in every reachable state. Before, every launch with no SessionEnd was recorded as
  aborted, so each sign-in read as a crash and the next launch warned of it (A1). Taking "no
  hook ever ran" for "no session" repairs A1 and breaks A2: a session that dies at its start
  reads as one that ended well. What the launch was is therefore recorded from its arguments,
  before the program starts. Before, each sign-in waited for the look (A6: 20 GB of build
  output, minutes without a word). Leaving it out for every account command breaks A4: the
  sweep refuses to settle a launch that took another compartment's information in
  (`--carries`) and has no snapshot. It is left out only when nothing is carried in.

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


def model(design, look="unless-idle"):
    """`design`: how the sweep knows an account command: "never" (before), "no-hook" (no hook
    of the launch ran) or "declared" (its start record says so). `look`: which launches look
    at the files first: "all" (before), "sessions" (no account command does) or "unless-idle"
    (all but an account command that carries nothing in)."""
    # state: kind, carries information in, has its snapshot, process alive, a hook ran,
    #        SessionEnd pending, recorded ("stuck": the sweep cannot settle it)
    init = (None, False, False, False, False, False, None)

    def actions(s):
        kind, carries, snap, alive, hooked, pending, recorded = s
        if kind is None:
            starts = []
            for k in ("session", "account"):
                for c in (False, True):
                    looks = {"all": True, "sessions": k == "session", "unless-idle": k == "session" or c}[look]
                    starts.append((f"cpt run starts: {k}{', carrying' if c else ''}", (k, c, looks, True, False, False, None)))
            return starts
        out = []
        if alive:
            out.append(("the process is gone", (kind, carries, snap, False, hooked, pending, recorded)))
            if kind == "session" and not hooked:
                out.append(("its first hook runs", (kind, carries, snap, alive, True, pending, recorded)))
            if kind == "session" and hooked and not pending:
                out.append(("SessionEnd", (kind, carries, snap, alive, hooked, True, recorded)))
        elif recorded is None and carries and not snap:
            out.append(("sweep: cannot settle it", (kind, carries, snap, alive, hooked, pending, "stuck")))
        elif recorded is None:
            account = {"never": False, "no-hook": not hooked, "declared": kind == "account"}[design]
            how = "ended" if pending or account else "aborted"
            out.append((f"sweep: {how}", (kind, carries, snap, alive, hooked, pending, how)))
        return out

    def invariant(s):
        kind, carries, snap, alive, _, pending, recorded = s
        if kind == "account" and recorded == "aborted":
            return "A1: a finished account command is recorded as aborted"
        if kind == "session" and recorded == "ended" and not pending:
            return "A2: a session that died is recorded as ended"
        if alive and recorded:
            return "A3: recorded while its process runs"
        if recorded == "stuck":
            return "A4: a launch the sweep cannot settle: no later launch starts"
        if kind == "session" and not snap:
            return "A5: a session started without the look at the files"
        if kind == "account" and snap and not carries:
            return "A6: an account command waited for the look at the files"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("How a launch whose process is gone is recorded")
    ok &= not report("every launch is a session (before; expect a counterexample)", check(*model("never")))
    ok &= not report("no hook ran, so no session (expect a counterexample)", check(*model("no-hook")))
    ok &= not report("every launch looks at the files (before; expect a counterexample)", check(*model("declared", "all")))
    ok &= not report("no account command looks (expect a counterexample)", check(*model("declared", "sessions")))
    ok &= report("recorded as an account command; it looks only when it carries information in", check(*model("declared")))
    sys.exit(0 if ok else 1)
