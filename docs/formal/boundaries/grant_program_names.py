"""Which program an extension grant runs when PATH changes between its acceptance and its run.

Code: src/proposal.rs `propose_ext` (a program setting given by bare name is refused, and the error names the path `host_program` finds for it; an absolute path inside the managed tree or cpt's folders is refused), `paths_in` and `names_program` (which settings name programs), `bare_programs` (the warning of `cpt ext check`, src/cli/setup.rs, for grants accepted before); the lookup is crates/cpt-client/src/platform.rs `find_on` through src/platform.rs `Facts::find`
Property: S (same) the program a grant runs is the file the person accepted, or nothing runs; B (box) it is never in a folder a session writes (the managed tree), for every PATH at acceptance and every PATH at the run
Result: holds for every pair of PATH values (each an ordered list of up to 3 of: the system's folder, the person's own folder, a folder in the tree, a relative entry), every set of folders holding the program, and every grant a proposal may give (a bare name, or the absolute path in each folder): 1681 PATH pairs x 8 layouts x 4 grants, 53792 cases. A grant by bare name, accepted as before when the program PATH found at acceptance was outside the tree, gives counterexamples to S and B: a program found nowhere at acceptance (none was shown) runs once PATH leads to one, and with PATH at acceptance [system] and at the run [tree] (or a relative entry), the tree's program runs as the person. The hint the refusal gives, proposed again, is accepted and runs the file it names

The model enumerates rather than steps: acceptance and the run are each one lookup, given
their own PATH value and the same files. Acceptance looks up with cpt's `find_on` (absolute
folders only). The run is the extension's own lookup, taken at its worst: it searches relative
entries too, and the relative entry leads into the tree (a session's working folder). A folder
in the tree is one a session writes; the system's and the person's folders are not.

Limits: the files do not change between acceptance and the run: a file replaced at the
accepted absolute path is the pin's work (crates/cpt-client/src/pinned.rs, a `sha256` beside
a `command`) and is not modelled; no sha256 is kept for a grant's programs. Which settings name
programs is `names_program`, taken as given: a program the extension reads from any other
setting is outside the model. A grant accepted before the refusal keeps its bare name and is
the old variant here; `cpt ext check` only warns of it, and the person proposes it again. A
path with a folder that is not absolute (`./x`, `~/x`, `bin/x`) is refused when proposed and
is not enumerated.
"""
import sys
from itertools import permutations, product

FOLDERS = ("system", "person", "tree")
# The relative entry ("." or an empty one): it leads to the extension's working folder,
# which a session decides: the tree, at worst.
RELATIVE = "."
ENTRIES = FOLDERS + (RELATIVE,)
WRITTEN_BY_A_SESSION = {"tree"}


def paths():
    """Each PATH value: up to 3 distinct entries, in order."""
    for n in range(4):
        yield from permutations(ENTRIES, n)


def layouts():
    """Which folders hold program `p`."""
    for held in product((False, True), repeat=len(FOLDERS)):
        yield {f for f, h in zip(FOLDERS, held) if h}


def find_on(path, holds):
    """cpt's lookup: absolute folders only, in PATH's order."""
    for e in path:
        if e != RELATIVE and e in holds:
            return e
    return None


def extension_lookup(path, holds):
    """The extension's own lookup, at its worst: a relative entry is the tree."""
    for e in path:
        folder = "tree" if e == RELATIVE else e
        if folder in holds:
            return folder
    return None


# The grants a proposal may give: the bare name, or the absolute path in a folder.
GRANTS = ("bare",) + tuple(f"/{f}/p" for f in FOLDERS)


def folder_of(grant):
    return grant.split("/")[1]


def propose_new(grant, accept_path, holds):
    """`propose_ext` now: (accepted file, None), or (None, the refusal's hint)."""
    if grant == "bare":
        # Refused; the error names the file cpt finds (or that none is found).
        found = find_on(accept_path, holds)
        return None, (f"/{found}/p" if found else None)
    if folder_of(grant) in WRITTEN_BY_A_SESSION:
        return None, None
    return grant, None


def run_new(accepted, run_path, holds):
    """An absolute grant runs that file, if it is there; PATH plays no part."""
    return folder_of(accepted) if folder_of(accepted) in holds else None


def propose_old(grant, accept_path, holds):
    """`propose_ext` before: a bare name was accepted unless PATH led into the tree; the
    person saw the program found, as NOT ABSOLUTE."""
    if grant == "bare":
        found = find_on(accept_path, holds)
        if found in WRITTEN_BY_A_SESSION:
            return None, None
        return ("bare", found), None
    if folder_of(grant) in WRITTEN_BY_A_SESSION:
        return None, None
    return (grant, folder_of(grant)), None


def run_old(accepted, run_path, holds):
    grant, _ = accepted
    if grant == "bare":
        return extension_lookup(run_path, holds)
    return folder_of(grant) if folder_of(grant) in holds else None


def seen_old(accepted):
    """What the person accepted: the file shown (for a bare name, the one found then)."""
    return accepted[1]


def violation(ran, seen):
    if ran is None:
        return None
    if ran in WRITTEN_BY_A_SESSION:
        return f"B: the program in the {ran} folder runs as the person"
    if ran != seen:
        shown = f"the {seen} folder's program" if seen else "a name no program was found for"
        return f"S: the person accepted {shown}, the {ran} folder's runs"
    return None


def check_new():
    n = 0
    for accept_path, run_path in product(list(paths()), repeat=2):
        for holds in layouts():
            for grant in GRANTS:
                n += 1
                accepted, hint = propose_new(grant, accept_path, holds)
                if accepted is not None:
                    bad = violation(run_new(accepted, run_path, holds), folder_of(accepted))
                    if bad:
                        return bad, (grant, accept_path, run_path, sorted(holds)), n
                if grant == "bare" and hint is not None:
                    # The hint proposed again: accepted unless it is in the tree, and it runs
                    # the file it names whatever PATH is at the run.
                    again, _ = propose_new(hint, accept_path, holds)
                    if (again is None) != (folder_of(hint) in WRITTEN_BY_A_SESSION):
                        return f"the hint {hint} is not taken as an absolute path", (grant, accept_path, run_path, sorted(holds)), n
                    if again is not None:
                        bad = violation(run_new(again, run_path, holds), folder_of(again))
                        if bad:
                            return bad, (hint, accept_path, run_path, sorted(holds)), n
    return None, None, n


def check_old():
    """The first counterexample to each of S and B."""
    found = {}
    for accept_path, run_path in product(list(paths()), repeat=2):
        for holds in layouts():
            for grant in GRANTS:
                accepted, _ = propose_old(grant, accept_path, holds)
                if accepted is None:
                    continue
                bad = violation(run_old(accepted, run_path, holds), seen_old(accepted))
                # B is reported in its strongest form: the person was shown a program
                # outside the tree, and the tree's runs.
                if bad and bad[0] not in found and (bad[0] == "S" or seen_old(accepted) is not None):
                    found[bad[0]] = (bad, (grant, accept_path, run_path, sorted(holds)))
    return found


def main():
    ok = True
    bad, case, n = check_new()
    if bad:
        print(f"bare names refused: fails: {bad} in {case}")
        ok = False
    else:
        print(f"bare names refused: S and B hold in all {n} cases (PATH at acceptance and at the run, layout, grant)")
    found = check_old()
    for prop in ("S", "B"):
        if prop not in found:
            print(f"bare names accepted: no counterexample to {prop} (expected one)")
            ok = False
            continue
        bad, (grant, accept_path, run_path, holds) = found[prop]
        print(f"  bare names accepted: {bad}; grant {grant}, PATH at acceptance {list(accept_path)}, at the run {list(run_path)}, p in {holds}")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
