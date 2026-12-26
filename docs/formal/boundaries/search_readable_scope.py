"""Which hits a scope search (no path) returns, and what provenance it leaves.

Code: src/mcp/search.rs `readable_folders` (own, common, and the folders
agreements in force open to the reader, without those whose owner refuses the
destination), `search_one` (each file judged by its own origins; only a file
with a returned hit tags the caller), src/access.rs `JudgeCache::judge_walk`
(a derived file does not refuse its folder), src/mcp/external/files.rs `search`
(`keep` is the egress check)
Property: R (returned) every returned hit is in a file the reader may read
whose origins may go to the destination; C (complete) a hit that may be
returned is returned, or the answer says it is truncated; T (tags) the tags
taken in are exactly the origins of the files with a returned hit; S (skipped)
the number of skipped files says nothing of an owner that refuses the
destination
Result: holds for five folders (own, common, an agreed folder whose owner
allows the destination, one whose owner does not, one no agreement opens) of
two files each, for every layout of hits, at most one derived file (from an
owner that allows the destination, or one that refuses it), and an answer with room for 0 to 3 hits or for all. Three old variants break it:
"scope" (return every readable hit, tag every searched folder), "union" (judge
a file by the origins of its whole folder), and "early" (tag before checking
that the hit fits)

The model enumerates rather than steps: one search reads each file once, in
order. Which folders are readable, and which owners allow a destination, are
taken as given.

Limits: one hit per file; the scan and entry budgets are not modelled (they
only end the search early, with truncated set). Concurrent changes (an
agreement ending mid-search) are not modelled.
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
FILES = tuple((folder, n) for folder in FOLDERS for n in (0, 1))
# Owners derived content may come from: does each allow the destination?
THIRD = {"third-open": True, "third-closed": False}
ROOMS = (0, 1, 2, 3, len(FILES))


def layouts():
    """At most one derived file, from one of the owners in THIRD."""
    yield {}
    for f in FILES:
        for a in THIRD:
            yield {f: a}


def origins(folder, derived):
    """Origins of a file: the agreement's owner, and what it was derived from."""
    out = {folder} if folder.startswith("agreed") else set()
    return out | derived


def may_go(tags):
    return all(THIRD[t] if t in THIRD else FOLDERS[t][1] for t in tags)


def may_read(folder, derived):
    """Derived content is passed on by neither common nor an agreement."""
    return FOLDERS[folder][0] and (folder == "own" or not derived)


def search(hits, foreign, room, variant):
    """One scope search. Returns (returned files, tags, skipped, truncated)."""
    returned, tags, skipped = [], set(), 0
    for folder, (readable, _) in FOLDERS.items():
        if not readable:
            continue
        files = [f for f in FILES if f[0] == folder]
        union = {foreign[f] for f in files if f in foreign}
        if variant == "scope":
            tags |= origins(folder, union)
        elif not may_go(origins(folder, set())):
            continue
        if variant == "union" and not may_read(folder, union):
            continue
        for f in files:
            derived = {foreign[f]} if f in foreign else set()
            if not may_read(folder, derived):
                skipped += 1
                continue
            file_tags = origins(folder, union if variant == "union" else derived)
            if f not in hits or (variant != "scope" and not may_go(file_tags)):
                continue
            if variant == "early":
                tags |= file_tags
            if len(returned) == room:
                return returned, tags, skipped, True
            returned.append(f)
            tags |= file_tags
    return returned, tags, skipped, False


def check(variant):
    """The names of the properties broken, with the first counterexample of each."""
    bad = {}
    for foreign in layouts():
        derived = {f: {foreign[f]} if f in foreign else set() for f in FILES}
        allowed = {f for f in FILES if may_read(f[0], derived[f]) and may_go(origins(f[0], derived[f]))}
        # Files a caller may be told were skipped.
        countable = sum(FOLDERS[f[0]][0] and f[0] != "agreed-closed" and not may_read(f[0], derived[f]) for f in FILES)
        for bits in product((False, True), repeat=len(FILES)):
            hits = {f for f, b in zip(FILES, bits) if b}
            for room in ROOMS:
                returned, tags, skipped, truncated = search(hits, foreign, room, variant)
                case = (sorted(hits), foreign, room, returned, sorted(tags), skipped)
                if not set(returned) <= allowed & hits:
                    bad.setdefault("R", case)
                if not truncated and not allowed & hits <= set(returned):
                    bad.setdefault("C", case)
                if tags != set().union(*(origins(f[0], derived[f]) for f in returned)):
                    bad.setdefault("T", case)
                if skipped > countable or (not truncated and skipped != countable):
                    bad.setdefault("S", case)
    return bad


def main():
    for variant, want in (("scope", "RTS"), ("union", "CT"), ("early", "T")):
        bad = check(variant)
        if not set(want) <= set(bad):
            print(f"old variant {variant!r} breaks only {sorted(bad)}, not {want}; the model checks too little")
            return 1
    bad = check("new")
    if bad:
        print(f"the property is broken: {bad}")
        return 1
    print("holds; the old variants scope, union and early break it")
    return 0


if __name__ == "__main__":
    sys.exit(main())
