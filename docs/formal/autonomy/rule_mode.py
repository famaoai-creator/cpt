"""A rule made live from the shadow by the person, while a hold is placed on it and a proposal is applied.

Code: src/proposal/rules.rs `set_rule_mode`; src/proposal.rs `locked` (the proposals' lock), `decide` (applying a proposed rule); src/autonomy/holds.rs `unless_rule_held`, `hold`; src/cli/autonomy.rs `mode`
Property: E (no hold is escaped) a rule that was held when the policy was written is not made live under its new id; R (the record starts anew) a rule whose mode was changed is not ready by agreements from before the change, also after a crash between the two writes; L (nothing lost) a rule applied from the queue is still in the policy after the mode changed, and the other way round
Result: holds in every reachable state, as the run prints them. Mutations give counterexamples: the hold read before the lock (E), the policy written outside the proposals' lock (L), the policy written before the record is restarted (R)

The second model is the record: the shadow rule S agrees with the person, is made live (as L),
is disagreed with and goes back to the shadow, where it has the id S again. Restarting S's
record comes before the policy is written; a crash may fall between any two writes.

Steps, interleaved: M (mode) takes the proposals' lock, then the holds' lock, reads the hold,
reads the policy, writes it, lets both go; H (hold) takes the holds' lock and holds the rule;
P (apply) takes the proposals' lock, reads the policy, writes it with one rule more.
A hold placed after the write names an id that is no longer a rule's: the person who holds
reads the rules again, so only holds from before the write count for E.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402


def model(early_read=False, no_proposal_lock=False):
    # (M pc, M saw held, M read, H pc, P pc, P read, proposals' lock, holds' lock, held, policy, bad)
    # policy: a frozenset of "live" (the rule is live) and "added" (the proposal's rule)
    init = ("start", None, None, "start", "start", None, None, None, False, frozenset(), "")

    def actions(s):
        m, saw, mread, hp, p, pread, pl, hl, held, pol, bad = s
        if bad:
            return []
        out = []

        def st(label, **k):
            d = dict(m=m, saw=saw, mread=mread, hp=hp, p=p, pread=pread, pl=pl, hl=hl, held=held, pol=pol, bad=bad)
            d.update(k)
            out.append((label, tuple(d[f] for f in ("m", "saw", "mread", "hp", "p", "pread", "pl", "hl", "held", "pol", "bad"))))

        if m == "start":
            if early_read:
                st("M: reads the hold, no lock", m="lock", saw=held)
            else:
                st("M: starts", m="lock")
        if m == "lock" and (no_proposal_lock or pl is None):
            st("M: proposals' lock", m="lock2", pl=pl if no_proposal_lock else "M")
        if m == "lock2" and hl is None:
            st("M: holds' lock", m="look", hl="M")
        if m == "look":
            seen = saw if early_read else held
            if seen:
                st("M: held, refused", m="done", hl=None, pl=None if pl == "M" else pl)
            else:
                st("M: not held, reads the policy", m="write", mread=pol)
        if m == "write":
            st("M: writes the policy", m="done", pol=mread | {"live"}, hl=None, pl=None if pl == "M" else pl,
               bad="E: a held rule was made live" if held else "")
        if hp == "start" and hl is None:
            st("H: holds the rule", hp="done", held=True)
        if p == "start" and pl is None:
            st("P: proposals' lock, reads the policy", p="write", pread=pol, pl="P")
        if p == "write":
            st("P: writes the policy with its rule", p="done", pol=pread | {"added"}, pl=None if pl == "P" else pl)
        return out

    def invariant(s):
        m, _, mread, _, p, _, _, _, _, pol, bad = s
        if bad:
            return bad
        if p == "done" and "added" not in pol:
            return "L: the applied rule is gone"
        if m == "done" and mread is not None and "live" not in pol:
            return "L: the mode change is gone"
        return None

    return check(init, actions, invariant)


def record(policy_first=False, no_restart=False):
    # (mode in the policy, agreements of S that count, of them from an earlier spell, step, spell)
    init = ("shadow", 0, 0, "idle", 0)

    def actions(s):
        mode, n, old, step, spell = s
        out = []
        if step == "idle" and mode == "shadow" and n < 2:
            out.append(("the person agrees with S", (mode, n + 1, old, step, spell)))
        if step == "idle" and mode == "shadow" and spell == 0:
            out.append(("S is made live", ("live", n, n, step, 1)))
        if step == "idle" and mode == "live":
            if no_restart:
                out.append(("back to the shadow, the record as it was", ("shadow", n, old, "idle", 1)))
            elif policy_first:
                out.append(("the policy says shadow", ("shadow", n, old, "restart", 1)))
            else:
                out.append(("S's record restarted", (mode, 0, 0, "write", 1)))
        if step == "restart":
            out.append(("S's record restarted", (mode, 0, 0, "idle", spell)))
            out.append(("crash before it", (mode, n, old, "idle", spell)))
        if step == "write":
            out.append(("the policy says shadow", ("shadow", n, old, "idle", spell)))
            out.append(("crash before it", (mode, n, old, "idle", spell)))
        return out

    def invariant(s):
        mode, n, old, _, _ = s
        return "R: S counts agreements from before it was live" if mode == "shadow" and old else None

    return check(init, actions, invariant)


if __name__ == "__main__":
    print("A rule made live by the person, beside a hold and an applied proposal")
    ok = report("as written: E, L", model())
    ok &= not report("the hold read before the lock (expect E)", model(early_read=True))
    ok &= not report("the mode written outside the proposals' lock (expect L)", model(no_proposal_lock=True))
    ok &= report("the record: R", record())
    ok &= not report("the policy written before the record is restarted (expect R)", record(policy_first=True))
    ok &= not report("the record never restarted (expect R)", record(no_restart=True))
    sys.exit(0 if ok else 1)
