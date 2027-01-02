"""A fetched artifact is kept only when it is whole and consistent, however the index writes it.

Code: src/kit/index.rs fetch (verify_tree, the answered and expected hashes, the kit's
own name and version) — the worker writes into a temporary sibling and cpt renames only
a verified tree into kit-fetches/<hash>/.
Property: an artifact kept in kit-fetches has no fault (every file as its manifest says,
nothing unnamed, no links, the hash the worker answered, the kit it was asked as); a crash
at any step leaves kit-fetches either whole or absent, never a partial tree.
Result: verification holds over all 64 fault combinations, the crash protocol in all
reachable states. Trusting the worker's answer alone keeps a tampered tree in 1 step;
renaming before verifying shows a partial or faulty tree in 1.

The worker is adversarial: it may write any tree and answer any hash. What the person then
does with a kept artifact (review, cpt kit check, install) is not modelled; neither is the
collision of two concurrent fetches (a rename of identical content is idempotent).

The screening model covers the filter stage `kit` of fetch and publish (src/kit/index.rs
screen): the verdicts are adversarial here (a filter may say anything), and the property is
that a refused artifact never lands anywhere — not in kit-fetches, not in the index — a held
one lands only after that content was let through (`cpt filter pass`: the person, or a filter
rule that names what was found, ../boundaries/filter_rule_pass.py), and a flagged one lands by a
rule's hand only then. What the filter says is not modelled as right or wrong: the gate must honor
whatever it says.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

# Faults an adversarial index can write into the tree or its answer.
TAMPERED = "tampered"     # a file's bytes differ from the manifest entry
UNNAMED = "unnamed"       # a file the manifest does not name
MISSING = "missing"       # a manifest-named file not in the tree
LINK = "link"             # a link or special file in the tree
LIED = "lied"             # the answered hash is not the tree's manifest hash
WRONGKIT = "wrongkit"     # kit.toml is not the name/version asked for
FAULTS = [TAMPERED, UNNAMED, MISSING, LINK, LIED, WRONGKIT]


def verification(trusting=False):
    # (faults frozenset, outcome): the adversary picks any subset of faults; the pipeline
    # decides kept or removed. kept must mean faultless.
    initial = (frozenset(), "writing")

    def catches(faults, trusting):
        if not trusting and faults & {TAMPERED, UNNAMED, MISSING, LINK}:
            return True  # verify_tree reads the tree back
        if faults & {LIED}:
            return True  # the answer is compared with the tree's own hash
        if faults & {WRONGKIT}:
            return True  # the kit's own name and version are compared
        return False

    def actions(s):
        faults, outcome = s
        if outcome != "writing":
            return
        for pick in range(1 << len(FAULTS)):
            chosen = frozenset(f for i, f in enumerate(FAULTS) if pick & (1 << i))
            outcome2 = "removed" if catches(chosen, trusting) else "kept"
            label = f"worker writes {sorted(chosen) or ['clean']}: {outcome2}"
            yield label, (chosen, outcome2)

    def invariant(s):
        faults, outcome = s
        if outcome == "kept" and faults:
            return f"a tree with {sorted(faults)} was kept"

    return check(initial, actions, invariant)


def atomicity(old=False):
    # (tmp, final): tmp is what the worker is writing beside kit-fetches (absent, partial,
    # faulty, whole); final is what sits at kit-fetches/<hash> (absent, whole — anything
    # else is the violation). cpt may stop dead in any state, so the invariant must hold in
    # every one: a rename is the only way final appears, and in the verified protocol a
    # rename happens only after verification passes.
    initial = (None, None)

    def actions(s):
        tmp, final = s
        if tmp is None:
            yield "fetch begins: the worker writes beside", ("partial", final)
        if tmp == "partial":
            yield "the worker finishes a faulty tree", ("faulty", final)
            yield "the worker finishes a whole tree", ("whole", final)
        if old:
            # Renaming whatever is there, then checking: the violation this protocol avoids.
            if tmp in ("partial", "faulty", "whole") and final is None:
                yield f"renamed unverified ({tmp})", (None, tmp)
        else:
            if tmp == "faulty":
                yield "verification reads it back: refused, removed", (None, final)
            if tmp == "whole" and final is None:
                yield "verified: renamed into place whole", (None, "whole")

    def invariant(s):
        tmp, final = s
        if final in ("partial", "faulty"):
            return f"a {final} tree is visible in kit-fetches"

    return check(initial, actions, invariant)




def screening():
    # (verdict, passed, by): the filter's strongest verdict for the artifact (pass,
    # flag, hold, refuse — adversarial), whether that content was let through
    # (`cpt filter pass`), and whose hand it landed by if it landed (nowhere, person, rule)
    # — kit-fetches and the index are the same landing for this property.
    initial = ("hold", False, "nowhere")

    def actions(s):
        verdict, passed, landed = s
        if landed != "nowhere":
            return
        for v in ("pass", "flag", "hold", "refuse"):
            for actor in ("person", "rule"):
                # The gate of src/kit/index.rs screen: what may land, for whom.
                blocked = v == "refuse" or (v == "hold" and not passed) or (v == "flag" and actor == "rule" and not passed)
                if not blocked:
                    yield f"{actor} runs it, filter says {v}: lands", (v, passed, actor)
                else:
                    yield f"{actor} runs it, filter says {v}: stopped", (v, passed, landed)
        if verdict in ("hold", "flag") and not passed:
            yield "let through (cpt filter pass)", (verdict, True, landed)

    def invariant(s):
        verdict, passed, landed = s
        if landed != "nowhere" and verdict == "refuse":
            return "a refused artifact landed"
        if landed != "nowhere" and verdict == "hold" and not passed:
            return "a held artifact landed and was not let through"
        if landed == "rule" and verdict == "flag" and not passed:
            return "a rule carried a flagged artifact that was not let through"

    return check(initial, actions, invariant)


if __name__ == "__main__":
    ok = report("verification keeps only the consistent", verification())
    ok &= not report("trusting the answer (expect a kept tampered tree)", verification(trusting=True))
    ok &= report("a crash leaves nothing partial visible", atomicity())
    ok &= not report("renaming before verifying (expect a visible faulty tree)", atomicity(old=True))
    ok &= report("the kit stage lands nothing refused, nothing held unpassed", screening())
    sys.exit(0 if ok else 1)
