"""C9: an item that goes from the compartment it came into (S) to another (R) lands in R's
inbox only after R's filters said it may (src/intake.rs `pull`, `stops_at`, `land_with`;
src/classify.rs `send`, `kept_back`, `release_held`, `decide`).

One item, which a route (or a decision) sends to R. R's filter holds it until a person lets
it through (`cpt filter pass`); an operator may tighten the filters again later (a changed
filter set checks content again). Neither of those two is under any lock.

  poll      under the intake lock: asks R's filters; held -> lands it in S and notes it as
            held for R; else lands it in R.
  release   (`release_held`, every poll's round; two may run at once: a watcher and a
            schedule): reads the note; asks the filters, outside the lock; then `send`.
  person    `cpt intake dispatch <item> R`: `send`.
  send      takes the intake lock; asks the filters again; held -> keeps the note, ends;
            else reads the item in S (gone -> ends), lands it in R, removes it from S,
            removes the note. The process may die after any step (the lock goes with it).

Invariants:
  X1  whoever lands the item in R held the intake lock at a moment when R's filters said it
      may go (nothing lands on an answer older than the lock)
  X2  once the item came in, it is in S or in R (never lost)

Known-bad variants:
  old       the poll lands the item in R and looks at it afterwards (the code before): it is
            in R's inbox while R's filter holds it
  precheck  `send` trusts the answer it got before taking the lock: the operator tightens
            the filters in between, and the item lands on the old answer

Not claimed: a filter tightened between `send`'s question and its landing (both inside the
lock, two steps) does not stop that landing: the decision stands as asked, as a write's does
(E9). A send that dies after removing the item from S leaves a stale note; the next release
finds no file and says so (an error row), until a person keeps or sends the item.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

SENDERS = ("release-a", "release-b", "person")


def model(old=False, precheck=False):
    # state: (verdict, in_s, in_r, note, lock, poll, senders, passes, tightens, dies, bad)
    #   verdict: "hold" | "go"      what R's filters say of the item now
    #   note: the item is noted as held for R
    #   lock: None | name of the holder of the intake lock
    #   poll: "start" | "locked" | "asked-go" | "asked-hold" | "landed-s" | "done"
    #   senders: per sender (pc, ok): pc in "idle" | "pre" | "wait" | "locked" | "read" |
    #            "land" | "remove" | "unnote" | "end"; ok: the filters said "may go" at some
    #            moment while it held the lock (what was so, not what it asked)
    #   bad: a landing in R by a process for which that was never so
    init = ("hold", False, False, False, None, "start", tuple(("idle", False) for _ in SENDERS), 1, 1, 1, False)

    def actions(s):
        verdict, in_s, in_r, note, lock, poll, senders, passes, tightens, dies, bad = s
        out = []

        def st(**kw):
            d = dict(verdict=verdict, in_s=in_s, in_r=in_r, note=note, lock=lock, poll=poll, senders=senders, passes=passes, tightens=tightens, dies=dies, bad=bad)
            d.update(kw)
            return (d["verdict"], d["in_s"], d["in_r"], d["note"], d["lock"], d["poll"], d["senders"], d["passes"], d["tightens"], d["dies"], d["bad"])

        # The person lets it through; the operator tightens the filters. No lock.
        if verdict == "hold" and passes:
            # Whoever holds the lock now holds it while the filters say "may go".
            seen = tuple((pc, ok or lock == n) for n, (pc, ok) in zip(SENDERS, senders))
            out.append(("a person lets it through", st(verdict="go", passes=passes - 1, senders=seen)))
        if verdict == "go" and tightens:
            out.append(("the operator tightens the filters", st(verdict="hold", tightens=tightens - 1)))

        # The poll that brings the item in.
        if poll == "start" and lock is None:
            out.append(("poll: takes the lock", st(lock="poll", poll="locked")))
        elif poll == "locked":
            if old:
                out.append(("poll: lands it in R (looks at it afterwards)", st(in_r=True, poll="done", lock=None, bad=True)))
            else:
                out.append((f"poll: asks R's filters: {verdict}", st(poll="asked-go" if verdict == "go" else "asked-hold")))
        elif poll == "asked-go":
            out.append(("poll: lands it in R", st(in_r=True, poll="done", lock=None)))
        elif poll == "asked-hold":
            out.append(("poll: lands it in S", st(in_s=True, poll="landed-s")))
        elif poll == "landed-s":
            out.append(("poll: notes it as held for R", st(note=True, poll="done", lock=None)))

        for i, name in enumerate(SENDERS):
            pc, ok = senders[i]

            def at(pc2, ok2=None, i=i, ok=ok):
                return senders[:i] + ((pc2, ok if ok2 is None else ok2),) + senders[i + 1:]

            def end(i=i):
                return senders[:i] + (("end", False),) + senders[i + 1:]

            holds = lock == name
            # It may die holding the lock, after any step (the lock goes with it).
            if holds and dies and pc in ("locked", "read", "land", "remove", "unnote"):
                out.append((f"{name}: dies", st(senders=end(), lock=None, dies=dies - 1)))
            if pc == "idle":
                if not note:
                    continue  # nothing waits: nothing to release or dispatch
                if name == "person" and not precheck:
                    out.append((f"{name}: dispatches it to R", st(senders=at("wait"))))
                else:
                    out.append((f"{name}: reads the note", st(senders=at("pre"))))
            elif pc == "pre":
                if verdict == "go":
                    out.append((f"{name}: asks the filters (no lock): go", st(senders=at("wait"))))
                else:
                    out.append((f"{name}: asks the filters (no lock): hold", st(senders=end())))
            elif pc == "wait" and lock is None:
                out.append((f"{name}: takes the lock", st(senders=at("locked", verdict == "go"), lock=name)))
            elif pc == "locked":
                if precheck:
                    out.append((f"{name}: goes on with the answer it had", st(senders=at("read"))))
                elif verdict == "go":
                    out.append((f"{name}: asks the filters (locked): go", st(senders=at("read"))))
                else:
                    out.append((f"{name}: asks the filters (locked): hold; it stays", st(senders=end(), lock=None, note=True)))
            elif pc == "read":
                if in_s:
                    out.append((f"{name}: reads the item in S", st(senders=at("land"))))
                else:
                    out.append((f"{name}: the item is gone from S; nothing sent", st(senders=end(), lock=None)))
            elif pc == "land":
                out.append((f"{name}: lands it in R", st(in_r=True, senders=at("remove"), bad=bad or not ok)))
            elif pc == "remove":
                out.append((f"{name}: removes it from S", st(in_s=False, senders=at("unnote"))))
            elif pc == "unnote":
                out.append((f"{name}: removes the note", st(note=False, senders=end(), lock=None)))
        return out

    def invariant(s):
        verdict, in_s, in_r, note, lock, poll, senders, passes, tightens, dies, bad = s
        if bad:
            return "the item landed in R, and R's filters never said it may while the lander held the lock"
        if poll == "done" and not (in_s or in_r):
            return "the item is lost"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    print("C9 an item crosses to another compartment's inbox only past that compartment's filters")
    good = True
    good &= not report("land, then look (the code before; expect a counterexample)", check(*model(old=True)))
    good &= not report("send trusts the answer from before the lock (expect a counterexample)", check(*model(precheck=True)))
    good &= report("as in src/intake.rs and src/classify.rs", check(*model()))
    sys.exit(0 if good else 1)
