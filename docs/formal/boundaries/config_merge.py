"""Merging a TOML fragment into a document: add-only, conflicts never overwritten, idempotent.

Code: src/merge.rs `edit` (and `says`, whose semantics the merge converges to), used by
  src/label.rs `edit` (`cpt label edit`), src/ext.rs `config_write` (`cpt config put` of the
  edit form), src/kit.rs `adopt` (`cpt kit adopt`)
Property: the merge is add-only (P1: nothing the document says is overwritten or lost);
  after a merge the document says the fragment or reports what it could not as conflicts
  (P2); merging is idempotent (P3)
Result: holds in all 204 reachable states. Variants that overwrite a different scalar,
  replace the `allow` array instead of uniting it, unite an array that is one value, or keep
  a conflict without reporting it give counterexamples (2 steps each)


The document here is one key `a` (absent, 0 or 1), one array `arr` over {x, y} compared
entry by entry (`allow`), and one array `args` compared as one value (a connector's args, a
role's write: absent, ["x"], ["y"] or ["y", "x"]); the fragment is fixed: `a = 1`,
`arr = ["x"]`, `args = ["x"]` — small, but every case of the merge is in it: the value
absent / equal / different, the array without / with / with more.
Meanwhile the person edits the document by hand as they like (any write, any time).

The merge is one step: `cpt label edit` and `cpt config put` compute it under the file's
lock, so nothing interleaves with it — that the lock makes the read-merge-write atomic is
what c3_label_narrow.py models for the same lock, and is not repeated here.

Invariants, in every reachable state:
* P1 (add-only): nothing is recorded as overwritten or taken away by a merge. A merge
  records an overwrite when the key was there before with another value and no longer has
  it (`args` as `a`), and a loss when an entry of `arr` the document had is gone.
* P2 (convergence): after a merge, the document says the fragment — `a` is 1, `arr` has x,
  `args` is ["x"] —
  or the key was a conflict at that merge (it already said something else, which stands).
* P3 (idempotent): after a merge, merging again changes nothing.

Variants:
* the merge as implemented                                  -> holds
* broken: a different scalar is overwritten                 -> counterexample (P1)
* broken: the array is replaced, not united                 -> counterexample (P1)
* broken: an array that is one value is united              -> counterexample (P1)
* broken: a conflicting key is kept, but not reported as a conflict
                                                             -> counterexample (P2 as it is
  meant: what a merge keeps must be reported, or `cpt kit adopt` would call the file's own
  value a conflict-free adoption — and `cpt kit status` would never stop saying it is not
  adopted)

Limits: removals (`remove` of the edit form) are not modeled — they are the deliberate
half of a replacement, not part of the add-only merge; `if_no_conflict` (all or nothing)
only takes the merge step away while there is a conflict; tables merge key by key, so the
scalar and array cases are the whole semantics; arrays of tables dedup by coverage (the
says() semantics) as the scalar array unions by membership, which the array case stands for.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

# The fragment, fixed: a = 1, arr has x, args is ["x"].
FA, FX, FARGS = 1, "x", ("x",)


def merging(a, arr, args, overwrite_scalar=False, replace_array=False, unite_args=False, silent_conflict=False):
    """One merge step of the fragment into (a, arr, args): the document after it, the keys it
    conflicted on, what it wrongly overwrote or lost (nothing, as implemented)."""
    bad = set()
    conflicts = set()
    if overwrite_scalar:
        if a is not None and a != FA:
            bad.add("overwritten")
        a2 = FA
    else:
        if a is None or a == FA:
            a2 = FA
        else:
            a2 = a
            if not silent_conflict:
                conflicts.add("a")
    if replace_array:
        lost = arr - {FX}
        if lost:
            bad.add("lost")
        arr2 = frozenset({FX})
    else:
        arr2 = arr | {FX}
    args2 = args
    if args is None:
        args2 = FARGS
    elif args != FARGS:
        if unite_args:
            args2 = args + tuple(x for x in FARGS if x not in args)
        if args2 != args:
            bad.add("overwritten")
        if args2 != FARGS and not silent_conflict:
            conflicts.add("args")
    return (a2, arr2, args2), frozenset(conflicts), frozenset(bad)


def model(overwrite_scalar=False, replace_array=False, unite_args=False, silent_conflict=False):
    # state: (a, arr, args, violations, merged, conflicts_at_merge)
    #   merged: the last step was a merge; conflicts_at_merge: its conflicting keys then.
    init = (None, frozenset(), None, frozenset(), False, frozenset())

    def actions(s):
        a, arr, args, viol, merged, conflicts = s
        out = []
        # The person edits by hand: anything, any time. Their writes are not violations;
        # they are what the merge must not destroy.
        for v in (None, 0, 1):
            if v != a:
                out.append((f"person: a becomes {v}", (v, arr, args, viol, False, conflicts)))
        for v in ("x", "y"):
            if v in arr:
                out.append((f"person: arr loses {v}", (a, arr - {v}, args, viol, False, conflicts)))
            else:
                out.append((f"person: arr gains {v}", (a, arr | {v}, args, viol, False, conflicts)))
        for v in (None, ("x",), ("y",), ("y", "x")):
            if v != args:
                out.append((f"person: args becomes {v}", (a, arr, v, viol, False, conflicts)))
        # The merge, one step under the file's lock.
        (a2, arr2, args2), cnfl, bad = merging(a, arr, args, overwrite_scalar, replace_array, unite_args, silent_conflict)
        if (a2, arr2, args2) != (a, arr, args) or not merged:
            out.append((f"merge into a={a}, arr={sorted(arr)}, args={args}", (a2, arr2, args2, viol | bad, True, cnfl)))
        return out

    def invariant(s):
        a, arr, args, viol, merged, conflicts = s
        if viol:
            return f"P1 broken: a merge {sorted(viol)} what was the person's"
        if merged:
            # P3: merging again changes nothing.
            after, _, _ = merging(a, arr, args)
            if after != (a, arr, args):
                return "P3 broken: merging again changes the document"
            # P2: the document says the fragment, or the key conflicted at that merge.
            if a != FA and "a" not in conflicts:
                return "P2 broken: merged, yet a neither is the fragment's nor conflicted"
            if args != FARGS and "args" not in conflicts:
                return "P2 broken: merged, yet args neither is the fragment's nor conflicted"
            if FX not in arr:
                return "P2 broken: merged, yet the array lacks what the fragment asks"
        return None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = True
    ok &= report("merge as implemented", model())
    ok &= not report("broken: a different scalar overwritten", model(overwrite_scalar=True))
    ok &= not report("broken: the array replaced, not united", model(replace_array=True))
    ok &= not report("broken: an array that is one value united", model(unite_args=True))
    ok &= not report("broken: a conflict kept but not reported", model(silent_conflict=True))
    sys.exit(0 if ok else 1)
