"""A pinned program's copy can be executed when pinned_command returns.

Code: crates/cpt-client/src/pinned.rs `writer`, `wait_for_writers`, `copy_to_run`
Property: while other threads start programs, the exec of the copy is never refused with
"Text file busy" (I1); what is hashed is written whole and nobody can write it any more (I2)
Result: holds in every reachable state. Before the fix (no wait after the close), and when the
lock is let go before the close, the exec is refused

Linux refuses to execute a file that any process has open for writing (ETXTBSY). A process
that starts a program on another thread gives the child a copy of every open file from the
fork to the exec (close-on-exec). flock belongs to the open file: closing lets it go only when
the last copy is closed.

Starter of the pinned program: open the copy for writing, locked -> write -> close -> wait
          until a lock on an open file of its own is granted -> hash -> exec the copy.
Others:   two threads, each: fork (the child copies the writing file if it is open) -> exec
          (the copy closes), up to twice.

Known bad: `wait=False` executes after its own close (the code before); `unlock=True` unlocks
before it closes, as files::Locked does, so the wait sees nothing.
Not modelled: the kernel lets go of the lock a moment before it stops counting the last copy
as a writer (both in one close); the bounded wait, which ends in an error and starts nothing.
"""
import sys
from explore import check, report

STARTS = 2
THREADS = 2


def model(wait=True, unlock=False):
    # state: (pc, locked, children: per thread None | "plain" | "copy", starts per thread)
    init = ("open", False, (None,) * THREADS, (0,) * THREADS)

    def actions(s):
        pc, locked, children, starts = s
        out = []
        after_close = "wait" if wait else "hash"
        if pc == "open":
            out.append(("pinned: open the copy for writing, lock it", ("write", True, children, starts)))
        elif pc == "write":
            out.append(("pinned: write the copy", ("close", locked, children, starts)))
        elif pc == "close":
            kept = locked and not unlock and "copy" in children
            out.append(("pinned: close the copy", (after_close, kept, children, starts)))
        elif pc == "wait" and not locked:
            out.append(("pinned: the lock is granted: no writer is left", ("hash", locked, children, starts)))
        elif pc == "hash":
            out.append(("pinned: hash the copy", ("exec", locked, children, starts)))
        elif pc == "exec":
            out.append(("pinned: exec the copy", ("busy" if "copy" in children else "runs", locked, children, starts)))
        for k in range(THREADS):
            def put(child, n):
                return children[:k] + (child,) + children[k + 1:], starts[:k] + (n,) + starts[k + 1:]

            if children[k] is None and starts[k] < STARTS:
                child = "copy" if pc in ("write", "close") else "plain"
                c2, s2 = put(child, starts[k] + 1)
                out.append((f"thread {k}: fork ({child})", (pc, locked, c2, s2)))
            elif children[k] is not None:
                c2, s2 = put(None, starts[k])
                # The last copy of the writing file closes: the OS lets go of its lock.
                kept = locked and (pc in ("write", "close") or "copy" in c2)
                out.append((f"thread {k}: exec", (pc, kept, c2, s2)))
        return out

    def invariant(s):
        pc, _, children, _ = s
        if pc == "busy":
            return "I1: the exec of the copy is refused (Text file busy)"
        if pc == "hash" and "copy" in children:
            return "I2: the copy is hashed while a child has it open for writing"
        return None

    return init, actions, invariant


def only_busy(m):
    """The same model, for the fault the issue names: I1 alone."""
    init, actions, invariant = m
    return init, actions, lambda s: invariant(s) if s[0] == "busy" else None


if __name__ == "__main__":
    ok = True
    print("pinned copy: it can be executed when pinned_command returns")
    ok &= not report("executed after its own close (expect a counterexample)", check(*only_busy(model(wait=False))))
    ok &= not report("unlocked before the close (expect a counterexample)", check(*only_busy(model(unlock=True))))
    ok &= report("closed, then waits for the lock", check(*model()))
    sys.exit(0 if ok else 1)
