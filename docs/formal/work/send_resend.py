"""An envelope of unknown outcome is posted again only where its receiver takes an id once.

Code: src/channel.rs `deliver_checked`, `resend`, `reconcile`, `Resend`
Property: two posts never overlap (P1); an envelope is posted again only if both its posts were
made under the declaration, and not by a process that read a hold (P2); it is posted at most
TRIES times (P3); one posted under the declaration whose outcome is not known is due again, or
the person was told (P4)
Result: holds in every reachable state. Known-bad variants give counterexamples: the due check
outside the lock (P1), a wait no longer than the answer's deadline (P1), an older post taken up
when the channel is declared later (P1: it may still be under way), a hold not read (P2), no limit (P3), the retry record
written only when a post fails (P4: a crash in the middle of a post leaves neither)

Two processes each read the fate and the holds, claim under the fates lock (the claim writes
how often it was posted and when it is next due), post, and record the answer. Any answer may
be lost, and a process may crash while it posts. Time is a counter: a post lasts one step at
most (the program is stopped at its deadline), and the next is due WAIT = 2 steps after a claim.
The person declares the channel, takes that back, holds sending, lifts it, and reconciles.

Limits: that the receiver takes an id once is its promise, assumed here; one that breaks it gets
the envelope up to TRIES times. A hold set between a process's reading of the holds and its
claim lets that one post through. The clock does not go back. What else is checked before each
post (destination, origin, filter, the envelope's sha256) is not part of this model.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TRIES = 3
END = 9


def model(outside=False, wait=2, adopts=False, blind=False, unlimited=False, late=False):
    # state: (time, declared, holds set so far and whether one stands, status,
    #         resend (tries, next) | None, processes, posts, promised, told, bad)
    # a process: (pc, since, held when it read): idle | claim | post | dead
    # promised: the last post was made under the declaration.
    init = (0, False, (0, False), "pending", None, (("idle", 0, False),) * 2, 0, False, False, None)
    names = ("t", "declared", "hold", "status", "resend", "procs", "posts", "promised", "told", "bad")

    def due(t, declared, status, resend):
        if status == "pending":
            return True
        if status != "sending" or not declared:
            return False
        if resend is None:
            return adopts
        return t >= resend[1] and (unlimited or resend[0] < TRIES)

    def actions(s):
        t, declared, hold, status, resend, procs, posts, promised, told, bad = s
        out = []

        def to(label, **change):
            out.append((label, tuple({**dict(zip(names, s)), **change}.values())))

        if bad:
            return out
        if t < END and all(pc != "post" or t == since for pc, since, _ in procs):
            to("time passes", t=t + 1)
        to(f"person: resend_by_id = {not declared}", declared=not declared)
        if hold[1]:
            to("person: lifts the hold", hold=(hold[0], False))
        elif hold[0] == 0:
            to("person: holds sending", hold=(1, True))
        for k, (pc, since, was_held) in enumerate(procs):
            def at(*p, k=k):
                return procs[:k] + (p,) + procs[k + 1:]

            if pc == "idle" and due(t, declared, status, resend) and (blind or not hold[1]):
                to(f"P{k}: reads that it is due", procs=at("claim", t, hold[1]))
            elif pc == "claim" and not (outside or due(t, declared, status, resend)):
                to(f"P{k}: refused, not due", procs=at("idle", 0, False))
            elif pc == "claim":
                again, wrong = posts > 0, None
                if any(p[0] == "post" for p in procs):
                    wrong = "P1: two posts at once"
                elif again and not (declared and promised):
                    wrong = "P2: posted again without the declaration"
                elif was_held:
                    wrong = "P2: posted by a process that read a hold"
                kept = ((resend[0] if resend else 0) + 1, t + wait) if declared else None
                to(f"P{k}: claims", status="sending", resend=None if late else kept, procs=at("post", t, False), posts=posts + 1, promised=declared, bad=wrong)
            elif pc == "post":
                idle = at("idle", 0, False)
                to(f"P{k}: answered", status="sent", resend=None, procs=idle)
                to(f"P{k}: the answer is lost", resend=(posts, t + wait) if late and promised else resend, procs=idle)
                to(f"P{k}: crashes while it posts", procs=at("dead", 0, False))
        if status == "sending" and resend and t >= resend[1] and (resend[0] >= TRIES or not declared):
            to("cpt: tells the person, not posted again", resend=None, told=True)
        if status == "sending" and not any(p[0] == "post" for p in procs):
            to("person: reconciles", status="sent", resend=None)
        return out

    def invariant(s):
        t, declared, hold, status, resend, procs, posts, promised, told, bad = s
        if bad:
            return bad
        if posts > TRIES:
            return f"P3: {posts} posts"
        posting = any(p[0] == "post" for p in procs)
        if status == "sending" and promised and not posting and resend is None and not told:
            return "P4: neither due again nor told"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("An envelope of unknown outcome is posted again only by its id")
    for name, bad in (
        ("the due check outside the lock", dict(outside=True)),
        ("a wait no longer than the deadline", dict(wait=1)),
        ("an older post taken up", dict(adopts=True)),
        ("a hold not read", dict(blind=True)),
        ("no limit", dict(unlimited=True)),
        ("the record written only on failure", dict(late=True)),
    ):
        ok &= not report(f"{name} (expect a counterexample)", check(*model(**bad)))
    ok &= report("as merged", check(*model()))
    sys.exit(0 if ok else 1)
