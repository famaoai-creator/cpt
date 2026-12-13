"""A write that waits for a rule's keys is decided by the ticks, once, one decision at a time.

Code: src/cli/matters.rs `acts_tick` (run by `cpt matter tick` and `cpt autonomy tick`) and
`cpt act deliver`; src/act.rs `keys_lock`, `key_task`, `deliver`; src/cli/decide.rs `turn_keys`
Property: the write is made at most once, whoever decides it: two ticks, a program's
`cpt act deliver` (a rule, with keys) and the person's (no keys) (K1); the keys of a
compartment never read at once (K2); the keys of an unchanged write say no at most once, and
are never started again once a no is recorded (K3)
Result: holds in every reachable state (as fixed). Without the keys lock, two ticks run the
keys at once (K2) and both say no (K3). With two texts for the keys (the tick's and
`cpt act deliver`'s, as before), a program's delivery asks them again after the tick's no (K3)

One write, pending. Actors:
  T1  a tick (`cpt matter tick`), two rounds; T2  another tick (`cpt autonomy tick`), one round
  Q   a program's `cpt act deliver`: a rule with the same keys
  P   the person's `cpt act deliver`: no keys, no keys lock
  H   a person's hold, placed once, at any moment
A keyed decider (T1, T2, Q), as the code does it:
  lock      try the compartment's keys lock; taken: the tick leaves it for its next round, Q is
            refused                                                     [act::keys_lock]
  recheck   not pending any more: leave it                              [fates]
  consider  held: the person's; its keys said no before about this text: the person's; else
            start the keys                                              [consider, turn_keys]
  key       the keys answer OK or no; a no is remembered by its text    [keys-refused.json]
  claim     held: refused; under the fates lock: pending -> executing, else refused [deliver]
  effect    the connector is called; the lock is let go
P claims and makes it at any moment (E1 models the claim itself, crashes and the envelope).
Not modelled: a hold placed after the claim's check of it and before the call (the
connector is still called: the hold stops what is not claimed yet).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

KEYED = ("T1", "T2", "Q")
ROUNDS = {"T1": 2, "T2": 1, "Q": 1}


def model(lock=True, one_task=True):
    # state: (status, effects, nos, after_no, running, holder, refused, held, pcs, rounds, p_done)
    pcs0 = tuple("lock" for _ in KEYED)
    rounds0 = tuple(ROUNDS[a] for a in KEYED)
    init = ("pending", 0, 0, 0, frozenset(), None, frozenset(), False, pcs0, rounds0, False)

    def task(a):
        # As fixed one text (act::key_task); before, cpt act deliver asked its own.
        return "write" if one_task or a != "Q" else "deliver-text"

    def actions(s):
        status, effects, nos, after_no, running, holder, refused, held, pcs, rounds, p_done = s
        out = []
        if not held:
            out.append(("H: holds the compartment", (status, effects, nos, after_no, running, holder, refused, True, pcs, rounds, p_done)))
        if not p_done:
            if status == "pending":
                out.append(("P: cpt act deliver: pending -> executing, made", ("done", effects + 1, nos, after_no, running, holder, refused, held, pcs, rounds, True)))
            else:
                out.append(("P: cpt act deliver: not pending, refused", (status, effects, nos, after_no, running, holder, refused, held, pcs, rounds, True)))
        for k, a in enumerate(KEYED):
            pc = pcs[k]
            if pc == "end":
                continue

            def go(new_pc, *, status=status, effects=effects, nos=nos, after_no=after_no, running=running, holder=holder, refused=refused, label):
                r = rounds
                if new_pc == "end":
                    # A round ends: the lock is let go; a tick with rounds left starts again.
                    holder = None if holder == a else holder
                    r = rounds[:k] + (rounds[k] - 1,) + rounds[k + 1:]
                    if r[k] > 0:
                        new_pc = "lock"
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                out.append((f"{a}: {label}", (status, effects, nos, after_no, running, holder, refused, held, pcs2, r, p_done)))

            if pc == "lock":
                if not lock:
                    go("recheck", label="(no keys lock)")
                elif holder is None:
                    go("recheck", holder=a, label="takes the keys lock")
                else:
                    go("end", label=f"the keys lock is {holder}'s: leaves it")
            elif pc == "recheck":
                if status != "pending":
                    go("end", label="not pending: leaves it")
                else:
                    go("consider", label="still pending")
            elif pc == "consider":
                if held:
                    go("end", label="held: the person's")
                elif task(a) in refused:
                    go("end", label="its keys said no about this before: the person's")
                else:
                    started = after_no + (1 if refused else 0)
                    go("key", running=running | {a}, after_no=started, label="starts the keys")
            elif pc == "key":
                go("claim", running=running - {a}, label="the keys say OK")
                go("end", running=running - {a}, nos=nos + 1, refused=refused | {task(a)}, label="the keys say no: remembered")
            elif pc == "claim":
                if held:
                    go("end", label="deliver: held, refused")
                elif status == "pending":
                    go("effect", status="executing", label="deliver: pending -> executing")
                else:
                    go("end", label="deliver: not pending, refused")
            elif pc == "effect":
                go("end", status="done", effects=effects + 1, label="the connector is called")
        return out

    def invariant(s):
        status, effects, nos, after_no, running, holder, refused, held, pcs, rounds, p_done = s
        if effects > 1:
            return f"K1: the write made {effects} times"
        if len(running) > 1:
            return f"K2: the keys read it at once for {sorted(running)}"
        if nos > 1:
            return f"K3: the keys said no {nos} times about the unchanged write"
        if after_no:
            return "K3: the keys started again after their no was recorded"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("a keyed write: decided by the ticks, once, one decision at a time")
    ok &= not report("mutation: no keys lock (expect: the keys read it at once)", check(*model(lock=False)))
    ok &= not report("before: two texts for the keys (expect: asked again after a no)", check(*model(one_task=False)))
    ok &= report("as fixed: K1-K3", check(*model()))
    sys.exit(0 if ok else 1)
