"""A program that calls another extension's (`cpt_client::uses`): who gets the request, and what runs.

Code: crates/cpt-client/src/uses.rs `Uses::call`, `resolve` (`cpt ext call` runs the same); crates/cpt-client/src/pinned.rs
  `pinned_command`
Property: S (stale) a call that starts after the person withdrew the provider, or accepted
  another, gives nothing to the one before; B (bytes) what gets a request is the program
  the person pinned; O (one) a call gives its request to one provider at most
Result: holds in all 1094 reachable states of two calls, among which the person changes the
  provider they accepted and someone replaces its program. Keeping the first call's answer for
  the second breaks S; running what the path holds instead of the copy that was hashed breaks
  B; trying the other provider after a failure breaks O

A call: ask cpt (which provider is accepted, its pin) -> copy its program -> hash the copy ->
run the copy with the request -> an answer, or a failure. The person accepts one of two
providers or none, at any time; a program may be replaced at any time.

Not claimed: a withdrawal while a call is under way counts from the next call. A program is
taken from the moment it is hashed; how its copy is made is docs/formal/pinned_copy.py.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

CALLS = 2


def model(ask_each=True, run_copy=True, retry=False):
    # accepted: "v", "c" or None; good: whether the path of v, c holds the pinned bytes;
    # settled: the provider cpt named; copy: whether the copy is the pinned bytes;
    # since: the providers accepted at some time since this call started;
    # given: who got the request, and whether what ran was pinned; left: changes to come
    init = ("start", "v", (True, True), None, None, frozenset(), (), 0, 3)

    def actions(s):
        pc, accepted, good, settled, copy, since, given, calls, left = s
        out = []
        if left:
            for who in ("v", "c", None):
                if who != accepted:
                    seen = since | {who} if pc != "start" else since
                    out.append((f"the person accepts {who}", (pc, who, good, settled, copy, seen, given, calls, left - 1)))
            for i, who in enumerate("vc"):
                if good[i]:
                    other = tuple(g and j != i for j, g in enumerate(good))
                    out.append((f"the program of {who} is replaced", (pc, accepted, other, settled, copy, since, given, calls, left - 1)))
        if pc == "start" and calls < CALLS:
            known = settled if not ask_each and calls else None
            out.append(("a call starts", ("copy" if known else "ask", accepted, good, known, None, frozenset({accepted}), (), calls + 1, left)))
        elif pc == "ask":
            out.append(("cpt answers", ("copy" if accepted else "start", accepted, good, accepted, None, since, given, calls, left)))
        elif pc == "copy":
            out.append(("the program is copied", ("hash", accepted, good, settled, good["vc".index(settled)], since, given, calls, left)))
        elif pc == "hash":
            out.append(("the copy is hashed", ("run" if copy else "start", accepted, good, settled, copy, since, given, calls, left)))
        elif pc == "run":
            what = copy if run_copy else good["vc".index(settled)]
            out.append(("it runs with the request", ("ran", accepted, good, settled, copy, since, given + ((settled, what),), calls, left)))
        elif pc == "ran":
            out.append(("it ends", ("start", accepted, good, settled, None, since, given, calls, left)))
            if retry and len(given) == 1:
                other = "c" if settled == "v" else "v"
                out.append(("it failed: the other is tried", ("copy", accepted, good, other, None, since | {other}, given, calls, left)))
        return out

    def invariant(s):
        since, given = s[5], s[6]
        if any(who not in since for who, _ in given):
            return "S: a provider withdrawn before the call started got its request"
        if not all(pinned for _, pinned in given):
            return "B: a program that is not the pinned one got a request"
        if len(given) > 1:
            return "O: one call gave its request to two providers"
        return None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = report("as implemented", model())
    for name, letter, broken in [
        ("the first answer kept", "S", {"ask_each": False}),
        ("the path run, not the copy", "B", {"run_copy": False}),
        ("another tried after a failure", "O", {"retry": True}),
    ]:
        result = model(**broken)
        report(f"broken: {name}", result)
        ok &= result[1] is not None and result[1][0].startswith(letter)
    sys.exit(0 if ok else 1)
