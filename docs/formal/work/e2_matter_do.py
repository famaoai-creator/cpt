"""E2: a matter's state-entry write (`do`) is asked once per stay, and asked again only as the
code says (src/matter.rs: tick_one, on_enter, do_already_asked, do_errored, unheld_after;
src/act.rs: request_now, finish, deliver).

E2a  retries. Two ticks of one matter, each under the matter lock (src/matter.rs `lock`): a
tick is one locked section, but the call it makes inline is long, and the person's hold and
unhold (src/autonomy.rs hold/unhold, not under the matter lock) and the clock run meanwhile.
A tick, holding the lock:
  check    held? -> stop. do_errored: a Done error|unknown fate with no unhold after its `at`
           -> hold the matter, stop. do_already_asked: a fate that is not (Done, error,
           reversible, unhold after its `at`) -> stop. Else request (a live rule: inline):
           envelope + fate Executing, at = now.
  call     the connector answers ok / error / nothing (unknown), or the process dies
           (the fate stays Executing; the lock is let go).
  finish   fate Done(outcome), at = (old) the time it was asked / (fixed) the time the answer
           came; the lock is let go.
unheld_after compares the unhold row's time (seconds) with `at`: old `>=`, fixed `>`.
The clock counts whole seconds and never goes back.
Invariants:
  R1 a second request for the stay only when every earlier one ended Done(error) and the
     person lifted a hold after that answer came (in the order things happened)
  R2 never a request after one whose outcome is unknown, or that never finished

E2b  a stale request. No live rule: the do waits (Pending). The matter goes A -> B -> A (a
re-entry is a new request: do_acts matches `matter_entry`), so A's second stay asks again.
The person delivers what waits (`cpt act deliver`, the queue).
  S1 no write asked in an earlier stay of a state is made during a later one
`old=True`: deliver checked only that the matter's current state allows the action.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

MAX_SEC = 2
MAX_REQ = 3
MAX_UNHOLD = 2


def retry_model(old=False):
    # reqs: tuple of (status, outcome, at, unheld_after_answer)
    # state: (sec, held, unholds(tuple of secs), reqs, lock_owner, pcs, bad)
    init = (0, False, (), (), "", ("idle", "idle"), "")
    TICKS = ("T1", "T2")

    def unheld_after(unholds, at):
        return any((u >= at) if old else (u > at) for u in unholds)

    def actions(s):
        sec, held, unholds, reqs, owner, pcs, bad = s
        if bad:
            return []
        out = []
        if sec < MAX_SEC:
            out.append(("a second passes", (sec + 1, held, unholds, reqs, owner, pcs, bad)))
        if not held:
            out.append((f"person holds the matter (s{sec})", (sec, True, unholds, reqs, owner, pcs, bad)))
        elif len(unholds) < MAX_UNHOLD:
            # Every request already answered now has an unhold after its answer.
            reqs2 = tuple((st, oc, at, ua or st == "done") for st, oc, at, ua in reqs)
            out.append((f"person lifts the hold (s{sec})", (sec, False, unholds + (sec,), reqs2, owner, pcs, bad)))
        for k, t in enumerate(TICKS):
            pc = pcs[k]

            def go(new_pc, *, held=held, reqs=reqs, owner=owner, bad=bad, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                out.append((f"{t}: {label}", (sec, held, unholds, reqs, owner, pcs2, bad)))

            if pc == "idle" and owner == "":
                if held:
                    go("idle", label="held: nothing")
                    continue
                errored = any(st == "done" and oc in ("error", "unknown") and not unheld_after(unholds, at) for st, oc, at, _ in reqs)
                if errored:
                    go("idle", held=True, label="do_errored: hold the matter")
                    continue
                asked = any(not (st == "done" and oc == "error" and unheld_after(unholds, at)) for st, oc, at, _ in reqs)
                if asked or len(reqs) >= MAX_REQ:
                    go("idle", label="do_already_asked: nothing")
                    continue
                why = ""
                if any(not (st == "done" and oc == "error" and ua) for st, oc, at, ua in reqs):
                    why = "R1/R2: asked again without an unhold after the earlier answer (or after an unknown one)"
                go("call", reqs=reqs + (("executing", "", sec, False),), owner=t, bad=why, label=f"request (inline), fate executing at s{sec}")
            elif pc == "call":
                i = len(reqs) - 1
                for oc in ("ok", "error", "unknown"):
                    at = reqs[i][2] if old else sec
                    r2 = reqs[:i] + (("done", oc, at, False),)
                    go("idle", reqs=r2, owner="", label=f"answer {oc}; finish: done, at s{at}")
                go("idle", owner="", label="dies during the call (fate stays executing)")
        return out

    def invariant(s):
        return s[6] or None

    return init, actions, invariant


def stale_model(old=False):
    # state: (state, entry, acts(tuple of (entry, status)), effects(tuple of (asked_entry, made_in_entry)), ticked(entry set))
    init = ("A", 1, ((1, "pending"),), (), frozenset({1}))

    def actions(s):
        st, entry, acts, effects, ticked = s
        out = []
        if st == "A" and entry < 3:
            out.append(("tick: a cause moves A -> B", ("B", entry, acts, effects, ticked)))
        if st == "B":
            out.append(("tick: a cause moves B -> A (a new stay)", ("A", entry + 1, acts, effects, ticked)))
        if st == "A" and entry not in ticked:
            # on_enter: do_acts matches matter_entry; none for this stay -> ask (pending).
            if not any(e == entry for e, _ in acts):
                out.append((f"tick: on_enter asks the do for stay {entry}", (st, entry, acts + ((entry, "pending"),), effects, ticked | {entry})))
        for i, (e, status) in enumerate(acts):
            if status != "pending":
                continue
            allowed = st == "A"  # matter_allows: the current state lists the action
            fresh = old or e == entry  # fixed: asked in this stay
            if allowed and fresh:
                a2 = acts[:i] + ((e, "done"),) + acts[i + 1:]
                out.append((f"person delivers the do of stay {e} (in stay {entry})", (st, entry, a2, effects + ((e, entry),), ticked)))
        return out

    def invariant(s):
        for asked, made in s[3]:
            if asked != made:
                return f"S1: the do asked in stay {asked} was made in stay {made}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E2a a state's do: asked again only after an error the person saw")
    ok &= not report("before the fix (expect: an unhold during the call lets the error be asked again)", check(*retry_model(old=True)))
    ok &= report("as fixed: R1, R2", check(*retry_model()))
    print("E2b a do asked in an earlier stay")
    ok &= not report("before the fix (expect: the first stay's do is made in the second)", check(*stale_model(old=True)))
    ok &= report("as fixed: S1", check(*stale_model()))
    sys.exit(0 if ok else 1)
