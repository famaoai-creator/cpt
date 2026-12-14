"""Which program a bare name on PATH is: the one cpt checks is the one it starts.

Code: crates/cpt-client/src/platform.rs `find_on`, `find_on_exts` (the one lookup); its users src/platform.rs `Facts::find_on`, `Facts::find` (the host's launches: src/ext.rs `pin_holds`, src/runtime.rs, src/perceive.rs, src/detect.rs, src/analyze.rs), src/proposal.rs `paths_in` (the check that an extension grant's PATH word is no program in the tree, cpt's configuration or its state, given the lookup by `propose_ext`), crates/cpt-client/src/pinned.rs `resolve`, crates/cpt-client/src/lib.rs `Cpt::installed`, projects/console/src/source.rs `find_cpt`, projects/browser/src/cdp.rs `candidates`
Property: A (agree) for every PATH layout the checker and the launcher pick the same file, or both none; R (runs) the file picked is one the OS runs (on Unix a regular file with an execute bit, on Windows a regular file); W (where) the pick does not depend on the folder the caller runs in
Result: holds for every layout of 3 PATH folders on Unix and on Windows (each folder absolute or relative, p a missing name, a folder, a file without an execute bit or a program, p.exe missing or a program; a relative folder seen differently from two current folders: 12800 layouts per OS). The old pair (the checker's own lookup in src/proposal.rs: an execute bit, no extensions; the launcher's `Facts::find_on`: any file, PATHEXT) gives counterexamples to A: on Unix a file without an execute bit (the checker passes over it, the launcher takes it), on Windows p.exe alone (the checker sees nothing, the launcher starts it). Searching relative folders gives one to A (each caller's folder holds something else); dropping the execute bit gives one to R

The model enumerates layouts rather than states: a lookup is a pure function of the PATH value
and the files, run once by the checker and once by the launcher. A relative folder (`.`, an
empty entry) leads to a different folder for each caller, so it has two views: what the
checker's current folder holds and what the launcher's holds.

Limits: the files do not change between the check and the launch (that is the pin's work:
crates/cpt-client/src/pinned.rs hashes the bytes that run). An extension that reads a grant's
word and finds it with a lookup of its own is outside the model; cpt's own programs use
`find_on`. PATH itself is the caller's: the checker and the launcher are given the same
value. Whether a grant's PATH word is pinned to its absolute path when the grant is accepted
is a separate open decision and is not modelled.
"""
import sys
from itertools import product

DIRS = 3
# What a folder holds under the names "p" and "p.exe".
P_KINDS = ("missing", "dir", "noexec", "exec")
EXE_KINDS = ("missing", "exec")
KINDS = tuple(product(P_KINDS, EXE_KINDS))
WINDOWS_EXTS = (".exe", ".cmd", ".bat", ".com")


def layouts():
    """Each layout: a list of folders (relative, kind seen by the checker, kind seen by the
    launcher). At most one folder is relative; its two views range independently."""
    for rel_at in [None] + list(range(DIRS)):
        for kinds in product(KINDS, repeat=DIRS):
            for other in KINDS if rel_at is not None else [None]:
                yield [(i == rel_at, k, other if i == rel_at else k) for i, k in enumerate(kinds)]


def entry(kind, name):
    p, exe = kind
    return {"p": p, "p.exe": exe}.get(name, "missing")


def regular(k):
    return k in ("noexec", "exec")


def runs(os_, k):
    return k == "exec" if os_ == "unix" else regular(k)


# The one lookup (find_on_exts): absolute folders only, extensions on Windows, a file the OS runs.
def find_on(os_, dirs, view, relative=False, exec_bit=True):
    exts = WINDOWS_EXTS if os_ == "windows" else ("",)
    for i, (rel, seen_by_checker, seen_by_launcher) in enumerate(dirs):
        if rel and not relative:
            continue
        kind = seen_by_checker if view == "checker" else seen_by_launcher
        for ext in exts:
            k = entry(kind, "p" + ext)
            if (runs(os_, k) if exec_bit else regular(k)):
                return (i, view if rel else "abs", "p" + ext)
    return None


def new_pair(os_, dirs):
    return find_on(os_, dirs, "checker"), find_on(os_, dirs, "launcher")


# What it replaces: src/proposal.rs `program_on_path` and src/platform.rs `Facts::find_on`.
def old_pair(os_, dirs):
    def checker():
        for i, (rel, k, _) in enumerate(dirs):
            e = entry(k, "p")
            if (e == "exec") if os_ == "unix" else regular(e):
                return (i, "checker" if rel else "abs", "p")
        return None

    def launcher():
        exts = WINDOWS_EXTS if os_ == "windows" else ("",)
        for i, (rel, _, k) in enumerate(dirs):
            for ext in exts:
                if regular(entry(k, "p" + ext)):
                    return (i, "launcher" if rel else "abs", "p" + ext)
        return None

    return checker(), launcher()


def relative_pair(os_, dirs):
    return find_on(os_, dirs, "checker", relative=True), find_on(os_, dirs, "launcher", relative=True)


def any_file_pair(os_, dirs):
    return find_on(os_, dirs, "checker", exec_bit=False), find_on(os_, dirs, "launcher", exec_bit=False)


def check(pair, os_):
    """The first property that fails and its layout, or None; and the layouts seen."""
    n = 0
    for dirs in layouts():
        n += 1
        checked, launched = pair(os_, dirs)
        if checked != launched:
            return f"A: the checker picks {checked}, the launcher {launched}", dirs, n
        if launched is not None:
            i, where, name = launched
            if where == "launcher":
                return f"W: the launcher starts {name} in relative folder {i}, which the checker's folder does not decide", dirs, n
            kind = entry(dirs[i][2], name)
            if not runs(os_, kind):
                return f"R: the launcher picks {name} in folder {i}, a {kind} the OS does not run", dirs, n
    return None, None, n


def main():
    ok = True
    for os_ in ("unix", "windows"):
        bad, dirs, n = check(new_pair, os_)
        if bad:
            print(f"{os_}: find_on fails: {bad} in {dirs}")
            ok = False
        else:
            print(f"{os_}: the one lookup holds A, R and W in all {n} layouts")
        for name, pair in (("the old pair of lookups", old_pair), ("searching relative folders", relative_pair), ("any file, no execute bit", any_file_pair)):
            bad, dirs, _ = check(pair, os_)
            if os_ == "windows" and pair is any_file_pair:
                # On Windows any regular file is what runs: the execute bit is a Unix guard.
                if bad:
                    print(f"{os_}: {name}: unexpected {bad}")
                    ok = False
                continue
            if not bad:
                print(f"{os_}: {name}: no counterexample (expected one)")
                ok = False
            else:
                print(f"  {os_}, {name}: {bad}; layout {dirs}")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
