"""Which hits a scope search (no path) returns, and what provenance it leaves.

Code: src/mcp/search.rs `search` and `readable_folders` (own, common, and the
folders agreements in force open to the reader), `search_one` (a hit is kept
only when `keep` accepts its file's origins; the audit line of a scope search
records only the returned hits' origins), src/mcp/external.rs `search` (the
destination must be allowed at all, then `keep` is the egress check per file)
Property: R (returned) every returned hit is in a folder the reader may read
and its file's origins may go to the destination; W (withheld) a hit that is
not returned leaves no provenance tag; T (tags) the tags taken in are exactly
the origins of the returned hits, so a negative or withheld scope tags nothing
Result: holds for every combination of four folders (own, common, an agreed
folder whose owner allows the destination, an agreed folder whose owner does
not, plus a folder no agreement opens), each with or without a hit and with
clean or foreign-derived content: 2^5 hit layouts x 2^5 content layouts. The
old variant (return every readable hit and tag every searched scope, as an
explicit-path search does) breaks R, W, and T: the agreed folder whose owner
refuses the destination returns its hit and tags the caller even when it has
no hit at all

The model enumerates folders rather than stepping: one search reads each
folder once. A folder is readable when it is own, common, or opened by an
agreement in force; `access::judge` deciding that, and the egress check
deciding which owners allow a destination, are taken as given. Content
derived from a third compartment carries that compartment as an origin, which
may refuse the destination even in an otherwise readable folder.

Limits: budgets (hits, bytes, entries) and truncation are not modelled; they
only drop returned hits, and a dropped hit's file still tags the caller in the
code when an earlier hit of the same file was returned. Concurrent changes
(an agreement ending mid-search) are not modelled: each folder is judged when
it is opened, and a folder that stopped being readable is skipped.
"""
import sys
from itertools import product

# folder: (readable, owner allows destination)
FOLDERS = {
    "own": (True, True),
    "common": (True, True),
    "agreed-open": (True, True),
    "agreed-closed": (True, False),
    "not-opened": (False, False),
}
NAMES = tuple(FOLDERS)


def search(hits, foreign, old):
    """One scope search. hits/foreign: folder -> bool. Returns (returned, tags)."""
    returned, tags = set(), set()
    for name in NAMES:
        readable, owner_allows = FOLDERS[name]
        if not readable:
            continue
        # Origins of a hit in this folder: the owner (unless own/common), plus
        # a third compartment when the content is derived from one that
        # refuses this destination.
        origins = set()
        if name.startswith("agreed"):
            origins.add(name)
        if foreign[name]:
            origins.add("third")
        may_go = owner_allows and not foreign[name]
        if old:
            # The explicit-path behavior applied to every folder: return what
            # is readable, tag the scope even for a negative result.
            tags |= origins
            if hits[name]:
                returned.add(name)
        elif hits[name] and may_go:
            returned.add(name)
            tags |= origins
    return returned, tags


def check(old):
    bad = []
    for hit_bits in product((False, True), repeat=len(NAMES)):
        for foreign_bits in product((False, True), repeat=len(NAMES)):
            hits = dict(zip(NAMES, hit_bits))
            foreign = dict(zip(NAMES, foreign_bits))
            returned, tags = search(hits, foreign, old)
            for name in returned:
                readable, owner_allows = FOLDERS[name]
                if not readable or not owner_allows or foreign[name]:
                    bad.append(("R", hits, foreign, name))
            # Tags are exactly the returned hits' origins.
            want = set()
            for name in returned:
                if name.startswith("agreed"):
                    want.add(name)
                if foreign[name]:
                    want.add("third")
            if tags != want:
                bad.append(("T/W", hits, foreign, (tags, want)))
    return bad


def main():
    old_bad = check(old=True)
    if not old_bad:
        print("old variant: no counterexample found; the model checks nothing")
        return 1
    new_bad = check(old=False)
    if new_bad:
        print(f"new variant breaks the property: {new_bad[0]}")
        return 1
    print(f"holds; old variant breaks it in {len(old_bad)} cases, e.g. {old_bad[0][0]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
