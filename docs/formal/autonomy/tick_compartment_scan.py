"""One compartment-discovery scan shared by one autonomy tick.

Code: src/run.rs `CompartmentScan::scan`, src/intake.rs `compartment_here`,
`compartments_from_scan`, `active_compartment_from_scan`, src/cli/autonomy.rs
`autonomy_tick`, and the `_in` entry points of expiry, backups, flows, acts,
matters, review and answer rules; src/run.rs `reached_without_symlink`;
src/intake.rs `broken_label`; src/queue.rs `sync_in`, `covers`
Property: C (complete) a valid compartment is a candidate even in a hidden or
deep folder; R (revalidated) a compartment closed, relabelled or removed after
the scan, or replaced (it or a folder above it) by a symlink, is not acted on from the scan's stale
evidence; N (next tick) a compartment created after the scan can be found by
the next tick, never by a scan object kept across ticks; F (fail closed) a
duplicate or unreadable discovery aborts the scan rather than becoming a
partial silent success; Q (queue) the queue sync of the tick ends a question
exactly when a walk of its own would: one of a compartment made, moved or
repaired after the scan stays, one of a compartment that is gone ends; T (told)
a label that stops any of its compartment's work is told as broken, also when
it still makes a compartment (a scout's cadence alone is wrong)
Result: holds exhaustively for plain/hidden/deep locations, unchanged/closed/
relabelled/removed/symlinked/parent-symlinked/created compartments,
no/duplicate/unreadable discovery errors, and two ticks (63 meaningful cases),
and for every question and label case. Eight faulty variants
have counterexamples: "stale" acts after a close, "reuse" never finds the
created compartment, "partial" acts despite a discovery error, "skip-hidden"
misses a valid hidden compartment, "follow-links" acts through the symlink,
"leaf-only" acts through a symlink above the folder, "stale-sync" ends the
question of a compartment the scan does not have, and "unlocated-only" does not
tell of a label that still makes a compartment

The model is deliberately small: one scan, one side-effecting action that
stands for the tick's label-dependent actions, and a second tick. It does not
model individual connectors, locks, audit lines or the exact error text; those
remain in the Rust tests and in the models of the subsystems that use them.
Path replacement is ordered before validation here; the smaller filesystem
race between validation and a following read is the existing TOCTOU limit, not
what this model adds. A duplicate label first created after the scan is outside
the scan evidence, as every late tree mutation was under repeated scans; it is
found by the next scan.
"""
import sys
from itertools import product

LOCATIONS = ("plain", "hidden", "deep")
EVENTS = ("unchanged", "closed", "relabelled", "removed", "symlinked", "parent-symlinked", "created")
ERRORS = (None, "duplicate", "unreadable")
LINKS = ("symlinked", "parent-symlinked")
GONE = ("relabelled", "removed") + LINKS


def meaningful(initial, event):
    """A created compartment was not there for the first scan; the others were."""
    return initial != (event == "created")


def one_tick(initial, location, event, error, variant):
    """(scan failed, candidate, acted) for one tick."""
    hidden_miss = variant == "skip-hidden" and location == "hidden"
    discovered = initial and not hidden_miss
    failed = error is not None
    if failed and variant == "partial":
        failed = False
    current_valid = event not in GONE
    if variant == "follow-links" and event in LINKS or variant == "leaf-only" and event == "parent-symlinked":
        current_valid = True
    current_active = event != "closed"
    if variant == "stale":
        now_valid = initial
        now_active = initial
    else:
        now_valid = current_valid
        now_active = current_active
    candidate = discovered and not failed
    acted = candidate and now_valid and now_active
    return failed, candidate, acted


def two_ticks(initial, location, event, error, variant):
    first = one_tick(initial, location, event, error, variant)
    if variant == "reuse":
        second = first[:3]
    else:
        # The second scan sees the tree as it is after the event. A created
        # compartment is initial evidence then; a removed, relabelled or symlinked one is not.
        later_initial = event == "created" or (initial and event not in GONE)
        later_event = "unchanged" if later_initial else event
        second_scan = one_tick(later_initial, location, later_event, None, "new")
        second = second_scan[:3]
    return first, second


def cases():
    for location, event, error in product(LOCATIONS, EVENTS, ERRORS):
        for initial in (False, True):
            if meaningful(initial, event):
                yield initial, location, event, error


def sync_ends(in_scan, active_now, cause_stands, variant):
    """Whether the sync ends an open question, given the scan's list read again now."""
    listed = in_scan and active_now
    if not listed and variant != "stale-sync":
        listed = active_now  # not covered: the tree is walked again
    return not (listed and cause_stands)


def told(makes_compartment, parses, variant):
    return not parses and not (variant == "unlocated-only" and makes_compartment)


def check_reads(variant):
    for case in product((False, True), repeat=3):
        in_scan, active_now, cause_stands = case
        if sync_ends(in_scan, active_now, cause_stands, variant) != (not (active_now and cause_stands)):
            return ("Q", case)
    for case in product((False, True), repeat=2):
        if told(*case, variant) != (not case[1]):
            return ("T", case)
    return None


def check(variant):
    """The first broken invariant, if any, and how many meaningful cases ran."""
    n = 0
    for initial, location, event, error in cases():
        n += 1
        first, second = two_ticks(initial, location, event, error, variant)
        failed, candidate, acted = first
        case = (initial, location, event, error)
        if initial and not failed and not candidate:
            return ("C", case), n
        if event in ("closed",) + GONE and acted:
            return ("R", case), n
        if event == "created" and not second[1]:
            return ("N", case), n
        if error is not None and (not failed or acted):
            return ("F", case), n
    return check_reads(variant), n


def main():
    bad, n = check("new")
    if bad:
        print(f"the new scan breaks {bad[0]} in {bad[1]}")
        return 1
    print(f"new: C, R, N, F, Q and T hold in {n} meaningful cases")
    expected = {"stale": "R", "reuse": "N", "partial": "F", "skip-hidden": "C", "follow-links": "R", "leaf-only": "R", "stale-sync": "Q", "unlocated-only": "T"}
    ok = True
    for variant, want in expected.items():
        bad, _ = check(variant)
        got = bad[0] if bad else None
        if got != want:
            print(f"faulty variant {variant}: no {want} counterexample (got {bad})")
            ok = False
        else:
            print(f"faulty variant {variant}: counterexample to {got} in {bad[1]}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
