"""C3: a rule only narrows a label, also while the person changes it (src/cli/setup.rs
`cpt label set`, src/label.rs `narrows`, `set`).

`cpt label set` asks `label::narrows` (reads .label.toml, compares) whether the new text only
narrows; if so a rule may decide it (`person_or_rule`), else only the person. Then
`label::set` reads the file again, checks `was` when the caller gave one, and renames the new
text over it. Meanwhile the person narrows the same label (`cpt label set`, or by hand).

Labels here are allow lists over {web, mail}. Start: {web, mail}. The person narrows it to
{mail} (takes `web` away). The rule's text is {web}: it narrows the label as the rule read
it, and widens the person's {mail}.

Each read of the file, each check, each rename is one step; a lock acquire is one step.

Invariant: no write by a rule makes the label wider than it was just before that write.

Variants:
* before, `was` not given (as `cpt label set` is usually fed)       -> counterexample
* before, even with set's read-check-rename as one step (the gap between narrows() and set)
                                                                     -> counterexample
* before, `was` = the sha256 the rule read                           -> counterexample (narrower window)
* the fix's check in `set` (a rule only narrows, against the text set reads), without a lock
                                                                     -> counterexample
* the fix: that check, and set's read-check-rename under a per-compartment lock that every
  `label::set` takes                                                 -> holds
* the fix, while the person edits the file by hand (no lock)         -> counterexample (a limit)
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

L0 = frozenset({"web", "mail"})
PERSON = frozenset({"mail"})
RULE = frozenset({"web"})


def model(was_given, check_in_set, lock, person_by_hand=False, atomic_set=False):
    # state: (file, lock_owner, rule_pc, rule_seen, rule_before, person_pc, widened)
    init = (L0, None, "narrows", None, None, "start", False)

    def actions(s):
        f, owner, rpc, seen, before, ppc, widened = s
        out = []

        def r(pc, label, **kw):
            t = dict(file=f, owner=owner, seen=seen, before=before, widened=widened)
            t.update(kw)
            out.append(("rule: " + label, (t["file"], t["owner"], pc, t["seen"], t["before"], ppc, t["widened"])))

        def p(pc, label, **kw):
            t = dict(file=f, owner=owner)
            t.update(kw)
            out.append(("person: " + label, (t["file"], t["owner"], rpc, seen, before, pc, widened)))

        # The rule (a program under the policy).
        if rpc == "narrows":
            if RULE <= f:
                r("lock" if lock else "read", "narrows(): reads %s, the text only narrows: the rule decides" % sorted(f), seen=f)
            else:
                r("done", "narrows(): the text widens %s: the person's alone" % sorted(f))
        elif rpc == "lock":
            if owner is None:
                r("read", "set: takes the label lock", owner="rule")
        elif rpc == "read":
            if was_given and f != seen:
                r("unlock", "set: reads %s; was != its sha256: refused" % sorted(f))
            elif check_in_set and not RULE <= f:
                r("unlock", "set: reads %s; the text now widens it: refused" % sorted(f))
            elif atomic_set:
                # Even were set's read and rename one step, the person's write between
                # narrows() and set is the gap: set must check what it reads itself.
                r("unlock", "set: reads %s, checks pass, renames %s over it (one step)" % (sorted(f), sorted(RULE)), file=RULE, widened=widened or not RULE <= f)
            else:
                r("rename", "set: reads %s, checks pass" % sorted(f), before=f)
        elif rpc == "rename":
            r("unlock", "set: renames %s over %s" % (sorted(RULE), sorted(f)), file=RULE, widened=widened or not RULE <= f)
        elif rpc == "unlock":
            r("done", "set: lets go of the lock", owner=None if owner == "rule" else owner)

        # The person narrows the label.
        if ppc == "start":
            if person_by_hand or not lock:
                p("read", "starts writing %s" % sorted(PERSON))
            elif owner is None:
                p("read", "set: takes the label lock", owner="person")
        elif ppc == "read":
            p("rename", "reads %s" % sorted(f))
        elif ppc == "rename":
            p("unlock", "renames %s over it" % sorted(PERSON), file=PERSON)
        elif ppc == "unlock":
            p("done", "done", owner=None if owner == "person" else owner)
        return out

    def invariant(s):
        return "a rule widened the label the person had narrowed" if s[6] else None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("C3 a rule only narrows a label, while the person changes it")
    ok &= not report("before, was not given (expect a counterexample)", check(*model(False, False, False)))
    ok &= not report("before, set's read and rename as one step (expect a counterexample)", check(*model(False, False, False, atomic_set=True)))
    ok &= not report("before, was given (expect a counterexample)", check(*model(True, False, False)))
    ok &= not report("check in set, no lock (expect a counterexample)", check(*model(False, True, False)))
    ok &= report("with the fix: check in set, under the label lock", check(*model(False, True, True)))
    ok &= not report("with the fix, the person edits by hand (expect a counterexample: a limit)", check(*model(False, True, True, person_by_hand=True)))
    sys.exit(0 if ok else 1)
