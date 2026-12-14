"""E2: a matter's state-entry write (`do`) is asked once per stay, and asked again only as the
code says (src/matter.rs: tick_one, on_enter, do_already_asked, do_errored, unheld_after;
src/act.rs: request_now, finish, deliver).

E2a  retries. Two ticks of one matter, each under the matter lock (src/matter.rs `lock`): a
tick is one locked section, but the call it makes inline is long, and the person's hold and
unhold (src/autonomy/holds.rs hold/unhold, not under the matter lock) and the clock run meanwhile.
A tick, holding the lock:
  check    held? -> stop. do_errored: a Done error|unknown fate nobody has spoken of, with no
           unhold after its `at` -> hold the matter, stop. do_already_asked: a fate that is
           neither (Done, error, reversible, unhold after its `at`) nor (Done, unknown, said
           not made) -> stop. Else request (a live rule: inline): envelope + fate Executing,
           at = now.
  call     the connector answers ok / error / nothing (unknown: it did not answer in time, or
           it or its bridge ended, which cpt now knows at once), or the process dies (the
           fate stays Executing; the lock is let go).
  finish   fate Done(outcome), at = (old) the time it was asked / (fixed) the time the answer
           came; the lock is let go.
Someone who looked (the person, or a rule that names the word) says of a Done fate whose
outcome is unknown that it was made or that it was not (src/act.rs settle: under the fates
lock, once, never of a fate whose call is under way). Of a fate left Executing by a process
that died they may say the same (src/act.rs left): it is then Done(unknown) with the word.
It runs beside the ticks.
unheld_after compares the unhold row's time (seconds) with `at`: old `>=`, fixed `>`.
The clock counts whole seconds and never goes back.
Invariants:
  R1 a second request for the stay only when every earlier one ended Done(error) and the
     person lifted a hold after that answer came, or ended Done(unknown) and was said not
     to be made after it ended (in the order things happened)
  R2 never a request after one whose outcome is unknown and of which that was not said, or
     that never finished (and of which nothing was said after its process died)
  R3 never a request after one that was said to be made
`early=True`: a mutation, the word may be said while the call is under way.
`made_again=True`: a mutation, do_already_asked lets a write said to be made be asked again.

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


def retry_model(old=False, early=False, made_again=False):
    # reqs: tuple of (status, outcome, at, unheld_after_answer, said)
    #   said: "" nothing; "made" / "not" said of a finished write (act::settle, under the
    #   fates lock: only a Done fate whose outcome is unknown, once); "early" said not made
    #   while the call was still under way (only in the mutation `early`).
    # state: (sec, held, unholds(tuple of secs), reqs, lock_owner, pcs, bad)
    init = (0, False, (), (), "", ("idle", "idle"), "")
    TICKS = ("T1", "T2")

    def unheld_after(unholds, at):
        return any((u >= at) if old else (u > at) for u in unholds)

    def again(r, unholds):
        """do_already_asked's `retriable`: this request does not stand in the way of another."""
        st, oc, at, _, said = r
        if st != "done":
            return False
        if oc == "error":
            return unheld_after(unholds, at)
        if oc == "unknown":
            return said in ("not", "early") or (made_again and said == "made")
        return False

    def rightly(r):
        """The same, in the order things happened: what R1-R3 allow."""
        st, oc, _, ua, said = r
        return st == "done" and ((oc == "error" and ua) or (oc == "unknown" and said == "not"))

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
            reqs2 = tuple((st, oc, at, ua or st == "done", said) for st, oc, at, ua, said in reqs)
            out.append((f"person lifts the hold (s{sec})", (sec, False, unholds + (sec,), reqs2, owner, pcs, bad)))
        # Someone who looked says whether a write of unknown outcome was made (cpt act settle:
        # the person or a rule; not under the matter lock, under the fates lock). Once.
        for i, (st, oc, at, ua, said) in enumerate(reqs):
            if said:
                continue
            if st == "done" and oc == "unknown":
                for word in ("not", "made"):
                    r2 = reqs[:i] + ((st, oc, at, ua, word),) + reqs[i + 1:]
                    out.append((f"someone says request {i + 1} was {'not made' if word == 'not' else 'made'}", (sec, held, unholds, r2, owner, pcs, bad)))
            elif st == "executing" and owner == "":
                # Left as being made: the process that made the call died, no answer will be
                # recorded (act::left: older than any call lasts, its session ended). The
                # word finishes it as unknown, now, and is kept with it.
                for word in ("not", "made"):
                    r2 = reqs[:i] + (("done", "unknown", sec, False, word),) + reqs[i + 1:]
                    out.append((f"someone says request {i + 1}, left as being made, was {'not made' if word == 'not' else 'made'}", (sec, held, unholds, r2, owner, pcs, bad)))
            elif early and st == "executing":
                r2 = reqs[:i] + ((st, oc, at, ua, "early"),) + reqs[i + 1:]
                out.append((f"someone says request {i + 1} was not made, while it is being made", (sec, held, unholds, r2, owner, pcs, bad)))
        for k, t in enumerate(TICKS):
            pc = pcs[k]

            def go(new_pc, *, held=held, reqs=reqs, owner=owner, bad=bad, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                out.append((f"{t}: {label}", (sec, held, unholds, reqs, owner, pcs2, bad)))

            if pc == "idle" and owner == "":
                if held:
                    go("idle", label="held: nothing")
                    continue
                errored = any(st == "done" and oc in ("error", "unknown") and not said and not unheld_after(unholds, at) for st, oc, at, _, said in reqs)
                if errored:
                    go("idle", held=True, label="do_errored: hold the matter")
                    continue
                asked = any(not again(r, unholds) for r in reqs)
                if asked or len(reqs) >= MAX_REQ:
                    go("idle", label="do_already_asked: nothing")
                    continue
                why = ""
                if any(r[4] == "made" for r in reqs):
                    why = "R3: asked again after a write that was said to be made"
                elif any(not rightly(r) for r in reqs):
                    why = "R1/R2: asked again without an unhold after the earlier answer, or after an unknown one nobody said (after it ended) was not made"
                go("call", reqs=reqs + (("executing", "", sec, False, ""),), owner=t, bad=why, label=f"request (inline), fate executing at s{sec}")
            elif pc == "call":
                i = len(reqs) - 1
                for oc in ("ok", "error", "unknown"):
                    at = reqs[i][2] if old else sec
                    r2 = reqs[:i] + (("done", oc, at, False, reqs[i][4]),)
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




def tamper_model(by_envelope=False, keyless=False):
    """E2c the duplicate check does not depend on the envelope. One stay, one irreversible
    do. The write is asked once; the compartment's sessions may rewrite or delete its
    envelope in out/ at any time; ticks keep coming.
    `by_envelope`: a mutation, do_acts matches by the envelope's fields (before the fix).
    Fixed: a keyed fate matches by its key, whatever becomes of the envelope. A keyless one
    (a write from before the keys) is matched by its pinned envelope while the envelope is
    verifiably what was asked; one whose envelope cannot be verified is unaccountable: the
    matter is held for a person once (told), and the write is never asked again either way.
    state: (asked, env, held, told)  env: none -> intact -> rewritten/deleted
    """
    init = (0, "none", False, False)

    def actions(s):
        asked, env, held, told = s
        out = []
        if asked == 0:
            # on_enter asks the do: fate (keyed unless keyless) + envelope intact.
            out.append(("tick asks the do", (1, "intact", False, told)))
        else:
            if env == "intact":
                out.append(("a session rewrites the envelope", (asked, "rewritten", held, told)))
                out.append(("a session deletes the envelope", (asked, "deleted", held, told)))
            elif env == "rewritten":
                out.append(("a session deletes the envelope", (asked, "deleted", held, told)))
            if held:
                out.append(("the person lifts the hold", (asked, env, False, True)))
            else:
                # A tick: what it finds decides whether it asks again.
                if by_envelope:
                    found = env == "intact"
                elif keyless:
                    found = True  # matched by the pinned envelope, or unaccountable: either way it stands in the way
                else:
                    found = True  # the fate's key matches whatever became of the envelope
                unaccountable = keyless and env in ("rewritten", "deleted") and not told
                if unaccountable:
                    out.append(("tick: the write cannot be told apart, the matter is held", (asked, env, True, told)))
                elif not found:
                    out.append(("tick asks the do again", (asked + 1, env, held, told)))
                else:
                    out.append(("tick: already asked, nothing", (asked, env, held, told)))
        return out

    def invariant(s):
        asked, env, held, told = s
        if asked > 1:
            return "R0: the stay's do was asked again"
        if not keyless and env in ("rewritten", "deleted") and held:
            return "a keyed write's matter is held for what became of an envelope: the key accounts for it"
        return None

    return init, actions, invariant


def earlier_model(by_time=True, same_second=False):
    """E2d a keyless write whose envelope cannot be verified: an earlier one, or this stay's?
    Times are whole seconds. An earlier write was answered at some time up to the entry of
    the stay (`entered`); the stay's own do is asked after the entry and answered later. The
    envelopes of both are lost; only the times in their fates are left.
    `by_time` False: before the fix, any such write stands in the way.
    `same_second`: a mutation, a write answered in the second of the entry is passed over too.
    state: (now, earlier, entered, own, asks)  a time is None until it happens
    """
    init = (0, None, None, None, 0)
    last = 3

    def passed_over(at, entered):
        return by_time and (at < entered or (same_second and at == entered))

    def actions(s):
        now, earlier, entered, own, asks = s
        out = []
        if now < last:
            out.append(("a second passes", (now + 1, earlier, entered, own, asks)))
        if entered is None:
            if earlier is None:
                out.append(("an earlier write is answered", (now, now, entered, own, asks)))
            else:
                out.append(("the matter enters the state", (now, earlier, now, own, asks)))
            return out
        standing = [at for at in (earlier, own) if at is not None and not passed_over(at, entered)]
        if not standing and asks < 2:
            out.append(("tick asks the do, and it is answered", (now, earlier, entered, now, asks + 1)))
        return out

    def invariant(s):
        now, earlier, entered, own, asks = s
        if asks > 1:
            return "R0: the stay's do was asked again"
        if entered is not None and earlier < entered and not passed_over(earlier, entered):
            return "T1: a write that ended before the stay began stands in its way"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("E2a a state's do: asked again only after an error the person saw")
    ok &= not report("before the fix (expect: an unhold during the call lets the error be asked again)", check(*retry_model(old=True)))
    ok &= not report("mutation: said not made while the call is under way (expect: asked again on a word nobody could have checked)", check(*retry_model(early=True)))
    ok &= not report("mutation: a write said to be made may be asked again (expect: asked after one that was made)", check(*retry_model(made_again=True)))
    ok &= report("as fixed: R1, R2, R3", check(*retry_model()))
    print("E2b a do asked in an earlier stay")
    ok &= not report("before the fix (expect: the first stay's do is made in the second)", check(*stale_model(old=True)))
    ok &= report("as fixed: S1", check(*stale_model()))
    print("E2c the duplicate check does not depend on the envelope")
    ok &= not report("mutation: matched by the envelope (expect: deleted or rewritten, it is asked again)", check(*tamper_model(by_envelope=True)))
    ok &= report("as fixed, keyed: R0, and no hold for what became of an envelope", check(*tamper_model()))
    ok &= report("as fixed, keyless (before the keys): R0", check(*tamper_model(keyless=True)))
    print("E2d an unverifiable write from before the keys is told from the stay's by its time")
    ok &= not report("before the fix (expect: one that ended before the stay stands in its way)", check(*earlier_model(by_time=False)))
    ok &= not report("mutation: one answered in the second of the entry is passed over (expect: the do is asked again)", check(*earlier_model(same_second=True)))
    ok &= report("as fixed: R0, T1", check(*earlier_model()))
    sys.exit(0 if ok else 1)
