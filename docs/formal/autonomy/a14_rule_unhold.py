"""A14: a rule lifts a hold (src/main.rs `cpt unhold`, src/autonomy/kernel.rs decide (src/autonomy/decide.rs
consider = gather + decide),
src/autonomy/holds.rs unhold_refused/unhold_by_rule, src/cli/decide.rs person_or_rule).

`unhold` is delegable: a program outside sessions lifts a hold by a live `unhold` rule. The
person keeps the brakes: no rule lifts every hold (`all`), the hold on lifting
(`decision:unhold`), or a hold on a rule that lifts holds (its own among them), and a hold
placed after a rule's decision still stops the lifting.

Processes, interleaved at every step:
  V  a program's `cpt unhold compartment:b` by unhold rule V:
       see (read the hold on the scope)  ->  decide (consider: V not held, the scope not
       refused; record)  ->  lift
       lift, fixed: one step under the autonomy lock: refuse if all, decision:unhold or
         rule:V is held now; lift only the hold seen, if it is still there (unhold_by_rule)
       lift, old: remove whatever hold the scope has now (unhold), no check
  W  the same for scope rule:U (U is the other unhold rule, held by its breaker), and for
     rule:V by V itself: both refused by unhold_refused at decide, in the fixed code
  P  the person: holds decision:unhold; lifts compartment:b and holds it again (a new hold)
  B  the breaker holds rule:U, rule:V (disagreements)

Invariants:
  K  no rule lifts all, decision:unhold, or a hold on an unhold rule
  N  a hold placed after a rule's decision is never lifted by that decision
  S  while decision:unhold is held, no rule lifts anything
Known bad: `old_lift` (the lift removes whatever the scope holds, unchecked), `no_refuse`
(unhold_refused removed: another rule frees a breaker's hold on an unhold rule).
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402

UNHOLD_RULES = ("U", "V")
# (process, rule, scope)
PROCS = (("V", "V", "compartment:b"), ("W1", "V", "rule:U"), ("W2", "U", "rule:V"))


def refused(rule, scope, no_refuse):
    if no_refuse:
        return False
    if scope in ("all", "decision:unhold"):
        return True
    return scope.startswith("rule:") and scope[5:] in UNHOLD_RULES


def model(old_lift=False, no_refuse=False):
    # holds: frozenset of (scope, gen); gen tells a hold from the one placed again on its scope
    # pcs: per process "see" | ("decide", seen) | ("lift", seen) | "done"
    # bad: the first invariant broken
    init = (frozenset({("compartment:b", 0)}), tuple("see" for _ in PROCS), 1, False, "")

    def held(holds, scope):
        return any(s == scope for s, _ in holds)

    def actions(s):
        holds, pcs, gen, rehold_done, bad = s
        if bad:
            return []
        out = []
        # the person
        if not held(holds, "decision:unhold"):
            out.append(("P: hold decision:unhold", (holds | {("decision:unhold", gen)}, pcs, gen + 1, rehold_done, bad)))
        old = next((h for h in holds if h[0] == "compartment:b"), None)
        if old and not rehold_done:
            new = (holds - {old}) | {("compartment:b", gen)}
            out.append(("P: unhold compartment:b, hold it again", (new, pcs, gen + 1, True, bad)))
        # the breaker
        for r in UNHOLD_RULES:
            if not held(holds, f"rule:{r}"):
                out.append((f"B: hold rule:{r}", (holds | {(f"rule:{r}", gen)}, pcs, gen + 1, rehold_done, bad)))
        for k, (p, rule, scope) in enumerate(PROCS):
            pc = pcs[k]

            def go(new_pc, label, holds2=holds, why=""):
                out.append((f"{p}({rule} {scope}): {label}", (holds2, pcs[:k] + (new_pc,) + pcs[k + 1:], gen, rehold_done, why)))

            if pc == "see":
                seen = next((h for h in holds if h[0] == scope), None)
                go(("decide", seen) if seen else "done", f"see {seen}")
            elif pc[0] == "decide":
                # consider: the rule's own hold, decision:unhold, all (the lifted scope itself excluded)
                blocks = {f"rule:{rule}", "decision:unhold", "all"} - {scope}
                if any(h[0] in blocks for h in holds) or refused(rule, scope, no_refuse):
                    go("done", "decide: the person's")
                else:
                    go(("lift", pc[1]), "decide: the rule's, recorded")
            elif pc[0] == "lift":
                seen = pc[1]
                if old_lift:
                    taken = {h for h in holds if h[0] == scope}
                else:
                    if any(h[0] in ("all", "decision:unhold", f"rule:{rule}") for h in holds):
                        go("done", "lift: held now, refused")
                        continue
                    taken = {seen} & holds
                why = ""
                for h in taken:
                    if h[0] in ("all", "decision:unhold") or (h[0].startswith("rule:") and h[0][5:] in UNHOLD_RULES):
                        why = f"K: rule {rule} lifted {h[0]}"
                    elif h != seen:
                        why = f"N: rule {rule} lifted {h}, placed after its decision on {seen}"
                    elif held(holds, "decision:unhold"):
                        why = f"S: rule {rule} lifted {h[0]} while decision:unhold is held"
                go("done", f"lift {sorted(taken)}", holds - taken, why)
        return out

    return init, actions, lambda s: s[4] or None


if __name__ == "__main__":
    ok = True
    print("A14 a rule lifts a hold, never the person's brakes")
    ok &= report("as merged: K, N, S", check(*model()))
    ok &= not report("old lift: whatever the scope holds, unchecked (expect N or S)", check(*model(old_lift=True)))
    ok &= not report("unhold_refused removed (expect K)", check(*model(no_refuse=True)))
    sys.exit(0 if ok else 1)
