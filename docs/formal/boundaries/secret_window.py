"""A secret typed into the OS's window: who may have it stored, and who gets to see it.

Code: src/cli/secrets.rs `setup_in_window`, src/secret_window.rs `open` and `ask`
Property: a value is stored only while the person's grant holds (W1); two windows are never
  open at once (W2); the caller is told names only (W3)
Result: holds in all reachable states for two callers. Variants that do not check the grant
  again after the window, take no lock, or let the caller read the window's output give
  counterexamples


Two consoles' calls (A, B) under one grant, which the person may revoke at any moment. Each:
  check   refuse unless the grant holds
  open    take the lock without waiting, or refuse
  typed   the person types a value, or cancels
  store   check the grant again, then store; then the window's lock is let go
Checking and storing are one step here: a revocation between the two, microseconds apart,
is not told apart from one just after the store. The person at a terminal is the case of a
grant that is never revoked.

Limits: a program that can see or drive the screen is not modeled; cpt cannot stop it here.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(again=True, lock=True, private=True):
    # (grant holds, (pc of A, pc of B), the caller saw a value, violation)
    init = (True, ("check", "check"), False, None)

    def actions(s):
        grant, pcs, seen, bad = s
        out = [("the person revokes the grant", (False, pcs, seen, bad))] if grant else []
        for i, who in enumerate("AB"):
            pc, other = pcs[i], pcs[1 - i]

            def to(nxt, seen=seen, bad=bad):
                return (grant, tuple(nxt if j == i else p for j, p in enumerate(pcs)), seen, bad)

            if pc == "check":
                out.append((f"{who}: check", to("open" if grant else "refused")))
            elif pc == "open":
                busy = lock and other in ("window", "store")
                out.append((f"{who}: open", to("refused" if busy else "window")))
            elif pc == "window":
                out.append((f"{who}: cancelled", to("done")))
                out.append((f"{who}: typed", to("store", seen=seen or not private)))
            elif pc == "store":
                if again and not grant:
                    out.append((f"{who}: refused after the window", to("refused")))
                else:
                    out.append((f"{who}: stored", to("done", bad=bad or (None if grant else "W1 broken: stored without the grant"))))
        return out

    def invariant(s):
        _, pcs, seen, bad = s
        if bad:
            return bad
        if pcs == ("window", "window"):
            return "W2 broken: two windows are open"
        return "W3 broken: the caller saw the value" if seen else None

    return init, actions, invariant


def main():
    ok = report("secret window: as implemented", check(*model()))
    for name, variant in [("no check after the window", dict(again=False)), ("no lock", dict(lock=False)), ("the caller reads the window", dict(private=False))]:
        _, bad = check(*model(**variant))
        print(f"  {'OK  ' if bad else 'FAIL'} {name}: {'counterexample: ' + bad[0] if bad else 'no counterexample found'}")
        ok = ok and bad is not None
    return ok


if __name__ == "__main__":
    sys.exit(0 if main() else 1)
