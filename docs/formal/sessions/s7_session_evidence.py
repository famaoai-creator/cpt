"""S7: the evidence for "this process runs inside an agent session" (src/main.rs
evidence_of, session_evidence, person, people_only).

A person-only operation is for a person at a terminal outside every session. Telling
them apart uses three pieces: the session's variables (which a session can remove, so
they are only positive evidence), the running launches of the current folder's tree,
and this process's parent chain. Two of the pieces can be missing rather than negative:
the tree's launches may be unreadable, and the chain may be cut short (a sandbox
refusing the look-up, a /proc one cannot see). Before the fix both were swallowed —
an unreadable scan counted as "no launches", a cut chain as the whole chain — and the
process passed as the operator.

This model enumerates every combination of the pieces and checks, of the decision the
code now makes:
  I1  fail closed: when any piece is missing, the process is not "outside".
  I2  nothing invented: "inside" requires positive evidence (the variables, or a launch
      really among the parents read).
  I3  the person passes: when every piece is present and nothing matches, the process
      is "outside" (a person at a terminal is not refused).
Known-bad variant `swallow`: missing pieces count as negative ones, as before the fix.
"""
import sys
import os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

VARS = ("set", "unset")
SCAN = ("no_tree", "error", "empty", "some")
CHAIN = ("whole_match", "whole_clean", "cut_match", "cut_clean")


def decide(variables, scan, chain, swallow=False):
    """The decision evidence_of makes: inside / outside / unclear."""
    if variables == "set":
        return "inside"
    if scan == "no_tree":
        return "outside"
    if scan == "error":
        return "outside" if swallow else "unclear"
    if scan == "empty":
        return "outside"
    # scan == "some": the chain is walked only now (a lazy piece, as in the code).
    if chain in ("whole_match", "cut_match"):
        return "inside"
    if chain == "cut_clean":
        return "outside" if swallow else "unclear"
    return "outside"


def check(swallow=False):
    bad = []
    for variables in VARS:
        for scan in SCAN:
            for chain in CHAIN:
                d = decide(variables, scan, chain, swallow)
                missing = scan == "error" or (scan == "some" and chain == "cut_clean")
                # I1: a missing piece never passes as outside.
                if missing and d == "outside":
                    bad.append(("I1", variables, scan, chain, d))
                # I2: inside needs positive evidence.
                positive = variables == "set" or (scan == "some" and chain.endswith("match"))
                if d == "inside" and not positive:
                    bad.append(("I2", variables, scan, chain, d))
                # I3: everything present and clean, nothing matching: outside.
                if variables == "unset" and scan == "some" and chain == "whole_clean" and d != "outside":
                    bad.append(("I3", variables, scan, chain, d))
                # The lazy piece: the chain may not matter when there is nothing to match.
                if scan in ("no_tree", "error", "empty") and not swallow:
                    pass  # decide() does not look at the chain in these cases at all
    return bad


def main():
    total = len(VARS) * len(SCAN) * len(CHAIN)
    bad = check()
    if bad:
        print(f"S7: {len(bad)} broken invariant(s) in {total} cases: {bad[0]}")
        return 1
    print(f"S7: all {total} cases hold (I1 fail closed, I2 nothing invented, I3 the person passes)")
    # The variant that swallows the missing pieces (the code before the fix) must break I1.
    broken = check(swallow=True)
    if not any(b[0] == "I1" for b in broken):
        print("S7: the swallowing variant does not break I1 — the model cannot tell the fix")
        return 1
    print(f"S7: the swallowing variant breaks I1 in {sum(1 for b in broken if b[0] == 'I1')} cases, as the code before the fix did")
    return 0


if __name__ == "__main__":
    sys.exit(main())
