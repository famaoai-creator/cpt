"""A filter rule lets content through only when it names all that was found, as it was found.

Code: src/filter.rs Outcome::to_name, waiting_kinds, pass_by_rule; src/autonomy/matching.rs
matches; src/cli/matters.rs filter_cmd
Property: F1 what a rule lets through was named by it, every finding of every stage that
looked: what holds by its kind, what only flags as `flag:<kind>`; F2 a rule never lets a
secret's kind through; F3 refused content goes through nobody's hand.
Result: holds over 2 stages, every finding of a card and of a secret at each (none, flag, hold,
refuse) and every rule. Naming the kind alone, a rule written for a held card clears a flag
(F1, before this change). Without looking again under the lock, what another stage found after
the rule was asked goes through with the rest (F2, a secret among it).

One content, looked at by stage 0 before the rule is asked; stage 1 may look at any moment.
Asking and passing are two steps (keys and the ledger are between them); passing reads the
findings again under the cache's lock. The person passes anything but what is refused. A
pattern (`flag:*`) and a kind like a secret are refused when the policy is loaded.
"""
import os
import sys
from itertools import product

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

NAMES = ("card", "flag:card")
FOUND = [f for f in product(("none", "flag", "hold", "refuse"), repeat=2)]


def to_name(found, kind_only=False):
    """What a rule must name for one stage's (card, secret) findings."""
    out = set()
    for kind, v in zip(("card", "secret"), found):
        if v != "none":
            out.add(kind if kind_only or v != "flag" else "flag:" + kind)
    return out


def model(first, second, rule, kind_only=False, recheck=True):
    # state: (has stage 1 looked, asked (the names, or None), passed by, what was let through)
    init = (False, None, None, ())

    def actions(s):
        looked, asked, by, let = s
        out = []
        found = (first, second) if looked else (first,)
        need = set().union(*(to_name(f, kind_only) for f in found))
        refused = any("refuse" in f for f in found)
        if not looked:
            out.append(("stage 1 looks", (True, asked, by, let)))
        if by is None and need:
            if not refused:
                out.append(("the person passes it", (looked, asked, "person", found)))
            if asked is None and not refused and need <= rule:
                out.append(("the rule is asked, and takes it", (looked, frozenset(need), by, let)))
            if asked is not None and not refused and (not recheck or need <= asked):
                out.append(("passed as the rule", (looked, asked, "rule", found)))
        return out

    def invariant(s):
        _, _, by, let = s
        for f in let:
            if "refuse" in f:
                return f"F3: refused content let through by {by}"
            if by == "rule" and f[1] != "none":
                return "F2: a rule let a secret's kind through"
            if by == "rule" and not to_name(f) <= rule:
                return f"F1: the rule named {sorted(rule)}, and {sorted(to_name(f))} went through"
        return None

    return init, actions, invariant


def every(**kw):
    """The first counterexample over all findings and rules, or the count of cases and passes."""
    n = passed = 0
    for first, second in product(FOUND, repeat=2):
        for named in product((False, True), repeat=len(NAMES)):
            rule = {x for x, on in zip(NAMES, named) if on}
            n += 1
            m = model(first, second, rule, **kw)
            r = check(*m)
            if r[1] is not None:
                return r, n, passed
            # Not vacuous: a rule passes what it named.
            need = to_name(first)
            passed += bool(need) and "refuse" not in first and need <= rule
    return None, n, passed


if __name__ == "__main__":
    ok = True
    bad, n, passed = every()
    print(f"filter rule: {n} cases, {passed} a rule lets through as first found")
    ok &= bad is None and passed > 0
    if bad:
        report("as fixed", bad)
    for label, kw in [("the kind alone is named (expect: F1)", {"kind_only": True}), ("not looked at again (expect: F2)", {"recheck": False})]:
        bad, _, _ = every(**kw)
        ok &= bad is not None and not report(label, bad)
    sys.exit(0 if ok else 1)
