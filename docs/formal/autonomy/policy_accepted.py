"""The rules as the person accepted them, while a program writes the rules' file and decisions are taken.

Code: src/autonomy/accepted.rs `limit`, `standing`, `writing`, `wrote`, `replaced`, `accept`; src/autonomy/decide.rs `consider`, `record`; src/proposal/rules.rs `write_rule`, `change_rule`
Property: W (nothing widens from outside) what a rule decides live is decided live by the policy the person last accepted or made too; N (narrowing is at once) what the file does not allow is not decided live, accepted or not; K (said once known) a file that differs from the accepted one is never shown as accepted; G (goes on) the person can always bring their own rules in force again
Result: holds in every reachable state, as the run prints them. Mutations give counterexamples: no record, as before the fix (W), only the rules compared and not their order and packs (W), cpt's own write accepting what it was written into (W), accepting what was not shown (W), an edited rule in force with fresh counts (D)

The policy is the sequence of its rules, first match deciding, as in `kernel::decide`: `s` a
rule in the shadow for the question, `L` a live one, `p` a control pack that keeps rules in
the shadow. `LW` lets the question be decided live; `sLW` does not, since `s` answers first;
nor does anything with `p`. So leaving something out can widen, and that is a program's edit
here too: P writes any of them over the file, at any time.

The person M: takes the file as it is on first use (before P writes), adds `L` or removes it
through cpt (`allow`, `remove`: cpt reads, changes and writes the file under its lock), looks
at the change and accepts what was shown. `meant` is the policy M last made or accepted so.

What is not modelled: P writing the record itself, or passing for the person at a terminal. It
runs as the same OS user, and nothing here stops it (README.md, the limits of A3; roadmap 8-2).
"""
import os
import sys
from itertools import combinations

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402

# Every policy of these parts, in the order that matters (a pack first, then the rules).
PARTS = ("p", "s", "L")
POLICIES = ["".join(c) for n in range(len(PARTS) + 1) for c in combinations(PARTS, n)] + ["Ls", "pLs"]


def answer(policy):
    """What the first rule answers: the rule and whether it decides live."""
    rules = policy.replace("p", "")
    if not rules:
        return None
    return rules[0], rules[0] == "L" and "p" not in policy


def in_force(policy, accepted, how):
    got = answer(policy)
    live = got is not None and got[1]
    if not live or how == "none" or policy == accepted:
        return live
    if how == "rules":
        return got[0] in accepted
    return answer(accepted) == got


def model(how="answers", launder=False, unseen=False):
    # (the file, the accepted policy, what M was shown, cpt's write under way, meant, cpt's own
    # writes left, bad)
    def start(policy):
        return policy, policy, None, None, policy, 2, ""

    def actions(s):
        file, acc, shown, mid, meant, left, bad = s
        out = []
        if bad:
            return out
        for p in POLICIES:
            if p != file:
                out.append((f"P writes {p or 'nothing'!r}", (p, acc, shown, mid, meant, left, bad)))
        if mid is None and left:
            for word, after in (("allow L", file if "L" in file else file + "L"), ("remove L", file.replace("L", ""))):
                out.append((f"M: {word}, cpt reads {file!r}", (file, acc, shown, (file == acc, after), meant, left - 1, bad)))
        if mid is not None:
            ok, after = mid
            took = ok or launder
            # M means this change of what M accepted, and nothing of what was in the file besides.
            out.append((f"cpt writes {after!r}", (after, after if took else acc, shown, None, after if ok else meant, left, bad)))
        if mid is None:
            out.append((f"M is shown {file!r}", (file, acc, file, mid, meant, left, bad)))
            if shown is not None and (shown == file or unseen):
                out.append((f"M accepts {file!r}", (file, file, None, mid, shown, left, bad)))
        return out

    def invariant(s):
        file, acc, _, _, meant, _, _ = s
        live = in_force(file, acc, how)
        if live and not (answer(meant) or (None, False))[1]:
            return f"W: {file!r} decides live, and the person has {meant!r}"
        if live and not (answer(file) or (None, False))[1]:
            return "N: decided live, and the file does not say so"
        if how != "none" and not launder and not unseen and acc != meant:
            return "K: shown as accepted, and the person did not"
        return None

    return start, actions, invariant


def goes_on(policy):
    """G: from every state, one where M's rule `L` decides, by M's own steps and M's editor (the
    write of the file by hand, which is P's step that writes `L`)."""
    start, actions, _ = model()
    seen, todo = {start(policy)}, [start(policy)]
    while todo:
        for _, t in actions(todo.pop()):
            if t not in seen:
                seen.add(t)
                todo.append(t)
    wants = {s for s in seen if s[0] == "L" and s[1] == "L"}
    grew = True
    good = set(wants)
    while grew:
        more = {s for s in seen - good if any(t in good for label, t in actions(s) if not label.startswith("P ") or label == "P writes 'L'")}
        good |= more
        grew = bool(more)
    print(f"  {'OK  ' if good == seen else 'FAIL'} G: the person's own rule can be in force again from {len(good)} of {len(seen)} states")
    return good == seen


def counts(same_rule):
    """D: a rule's `daily` is counted by its id, which is a hash of what it says. P rewrites the
    rule in other words of the same cap; `same_rule`: the accepted policy must have that very rule."""
    cap = 2

    def actions(s):
        rule, used, total = s
        out = [(f"P writes the rule as r{n}", (n, used, total)) for n in (0, 1) if n != rule]
        if used[rule] < cap and (rule == 0 or not same_rule):
            out.append((f"r{rule} decides", (rule, tuple(u + (i == rule) for i, u in enumerate(used)), total + 1)))
        return out

    return check((0, (0, 0), 0), actions, lambda s: f"D: {s[2]} decided in a day, and {cap} allowed" if s[2] > cap else None)


if __name__ == "__main__":
    print("The rules as accepted, and a program that writes their file")
    ok = True
    for first in ("", "s", "sL", "pL", "L"):
        start, actions, invariant = model()
        ok &= report(f"as written, from {first!r}: W, N, K", check(start(first), actions, invariant))
    ok &= goes_on("L")
    for name, k, first in [
        ("before the fix: the file alone (expect W)", dict(how="none"), ""),
        ("the rule known, its order and packs not compared (expect W)", dict(how="rules"), "sL"),
        ("cpt's write accepts what it was written into (expect W)", dict(launder=True), ""),
        ("accepted without being as shown (expect W)", dict(unseen=True), ""),
    ]:
        start, actions, invariant = model(**k)
        ok &= not report(name, check(start(first), actions, invariant))
    ok &= report("the very rule accepted: D", counts(True))
    ok &= not report("a rule like it is enough (expect D)", counts(False))
    sys.exit(0 if ok else 1)
