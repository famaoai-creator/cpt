"""E1: a deferred write is made at most once, only after its approval, and with the arguments
it was asked with (src/act.rs: request, deliver, finish; src/cli/matters.rs: acts_tick;
src/queue.rs: decide "act").

One action `a` was asked with arguments "x" (`request`: the envelope in <c>/out/act/<id>.json,
the fate Pending in <state>/act/<c>.json). Actors:
  S  the compartment's session: it may rewrite its own out/ at any moment (the envelope's
     args become "y"), once.
  P  the person:  read the envelope (cpt queue shows it) -> deliver
  R  a live rule (acts_tick): read the envelope (its keys review it) -> deliver
Each deliver, as src/act.rs does it:
  load     read the envelope file (one read)                       [act::load]
  claim    under the fates lock, atomic: status == Pending?  (fixed: and the envelope's pin
           equals the one kept in the fate) -> Executing; else refuse  [with_fates]
  log      the "executing" row                                     [log]
  call     the connector is called with the loaded args: the effect [call]
  finish   under the fates lock: Done                              [finish]
A process may crash after any step (it stops; flock is let go). A later tick lists only
Pending fates (act::pending): an Executing fate is never made again.

Invariants:
  I1 at most one effect for the action
  I2 every effect carries the args it was asked with ("x")
  I3 every effect comes after an "executing" row, and after an approval (P or R read it)
  I4 the answer is told only to the matter the write was asked for (the session's rewrite
     also renames the matter, m1 -> m2; finish reads the file again after the call)
`old=True`  : the code before this change (no pin: deliver makes what the file says now).
`racy=True` : a mutation, the Pending check read outside the lock (check-then-act).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

ACTORS = ("P", "R")


def matter_of(args):
    # The envelope as asked names matter m1; the session's rewrite names m2.
    return "m1" if args == "x" else "m2"


def model(old=False, racy=False, skip=()):
    # state: (file_args, status, effects(tuple of args), rows(tuple), pcs, local_args, approved, crashed, session_wrote)
    init = ("x", "pending", (), (), ("read", "read"), ("", ""), frozenset(), frozenset(), False)
    PIN = "x"  # request() kept pin(envelope) in the fate when it was asked

    def actions(s):
        file_args, status, effects, rows, pcs, local, approved, crashed, wrote = s
        out = []
        if not wrote:
            out.append(("S: rewrites out/act/<id>.json (args y)", ("y", status, effects, rows, pcs, local, approved, crashed, True)))
        for k, p in enumerate(ACTORS):
            pc = pcs[k]
            if p in crashed or pc == "done":
                continue

            def go(new_pc, *, file_args=file_args, status=status, effects=effects, rows=rows, loc=None, approved=approved, told="", label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                local2 = local if loc is None else local[:k] + (loc,) + local[k + 1:]
                rows2 = rows + (("told", told),) if told else rows
                out.append((f"{p}: {label}", (file_args, status, effects, rows2, pcs2, local2, approved, crashed, wrote)))

            if pc == "read":
                go("load", approved=approved | {p}, label=f"reads the envelope (args {file_args}) and approves")
            elif pc == "load":
                go("claim", loc=file_args, label=f"act::load (args {file_args})")
            elif pc == "claim":
                if racy:
                    if status == "pending" and local[k] == PIN:
                        go("claim2", label="reads status pending, pin matches (outside the lock)")
                    else:
                        go("done", label="not pending or not pinned: refuse")
                else:
                    pinned = old or local[k] == PIN
                    if status == "pending" and pinned:
                        go("log", status="executing", label="with_fates: pending -> executing")
                    elif status != "pending":
                        go("done", label="with_fates: not pending, refuse")
                    else:
                        go("done", label="with_fates: the envelope is not the one asked, refuse")
            elif pc == "claim2":
                go("log", status="executing", label="with_fates: -> executing (no re-check)")
            elif pc == "log":
                go("call", rows=rows + ("executing",), label="log executing")
            elif pc == "call":
                go("finish", effects=effects + (local[k],), label=f"call the connector (args {local[k]})")
            elif pc == "finish":
                # finish loads the envelope again and tells its matter (the session may have
                # rewritten it during the call); fixed: not when it no longer matches the pin.
                told = matter_of(file_args)
                if not old and file_args != PIN:
                    told = ""
                go("done", status="done", told=told, label=f"finish: done, tells matter {told or '(none)'}")
            # crash after any step
            if pc not in ("done",):
                out.append((f"{p}: crashes", (file_args, status, effects, rows, pcs, local, approved, crashed | {p}, wrote)))
        return out

    def invariant(s):
        file_args, status, effects, rows, pcs, local, approved, crashed, wrote = s
        if len(effects) > 1:
            return f"I1: {len(effects)} effects for one action"
        if "I2" not in skip and any(a != "x" for a in effects):
            return f"I2: an effect with args {effects}, asked with x"
        if effects and (rows.count("executing") < 1 or not approved):
            return "I3: an effect before its executing row or approval"
        if any(r[0] == "told" and r[1] != "m1" for r in rows if isinstance(r, tuple)):
            return "I4: the answer moved a matter the write was not asked for"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E1 a deferred write: at most once, approved, with the asked args")
    ok &= not report("before the fix (expect: the session's args are made)", check(*model(old=True)))
    ok &= not report("mutation: the pending check outside the lock (expect: two effects)", check(*model(racy=True)))
    ok &= not report("before the fix, I4 alone (expect: the rewrite during the call moves m2)", check(*model(old=True, skip=("I2",))))
    ok &= report("as fixed: I1-I4", check(*model()))
    sys.exit(0 if ok else 1)
