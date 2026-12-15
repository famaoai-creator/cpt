"""Which program a bare name on PATH is: the one cpt checks is the one it starts.

Code: crates/cpt-client/src/platform.rs `find_on`, `find_on_exts` (the one lookup) and `program`, `program_exts`, `program_on_path` (the one resolution to an absolute path, which refuses `./x` and `bin/x`); its users src/platform.rs `Facts::find_on`, `Facts::find` (the host's launches: src/ext.rs `pin_holds`, src/runtime.rs, src/perceive.rs, src/detect.rs, src/analyze.rs), src/adapter/mod.rs `program_to_run`, `program_path`, `installed_at`, crates/cpt-client/src/pinned.rs `resolve`, `holds`; the spawn sites that start the resolved path and not the name (tests/boundaries.rs `every_program_the_core_starts_is_resolved_first` lists them all): src/gate.rs `Gate::answer`, src/agent.rs `Server::start` and `key_from`, src/mcp_bridge.rs `run_stdio`, src/cli/secrets.rs `with_secrets`, src/channel.rs `Prog::run_within`, src/cli/launch.rs, src/detect.rs `version`, src/hosted.rs `Use::command`, src/analyze.rs `prove_with_config`, src/runtime.rs `extract`, src/platform.rs `quiet`, src/cli/intake.rs `scheduler_output`, src/device.rs `deliver`, src/seam/snapshot.rs `capture_checked`, src/perceive.rs `helper`, src/boxed.rs `session_main`; src/proposal.rs `paths_in` (the check of an extension grant's program settings: a bare name is refused with the absolute path it names, see grant_program_names.py), crates/cpt-client/src/pinned.rs `resolve`, crates/cpt-client/src/lib.rs `Cpt::installed`, projects/console/src/source.rs `find_cpt`, projects/browser/src/cdp.rs `candidates`
Property: A (agree) for every PATH layout the checker and the launcher pick the same file, or both none, and the launcher starts the file it picked (the resolved absolute path, never the name for the OS to look up again); R (runs) the file picked is one the OS runs (on Unix a regular file with an execute bit, on Windows a regular file); W (where) the pick does not depend on the folder the caller runs in; N (named) a name that already has an extension (p.exe) picks the first absolute folder's runnable file of exactly that name, and no PATHEXT is added to it
Result: holds for every layout of 3 PATH folders on Unix and on Windows, for a bare name p and for a name with an extension p.exe (each folder absolute or relative, the name a missing name, a folder, a file without an execute bit or a program, the name with .exe added missing or a program; a relative folder seen differently from two current folders: 12800 layouts per OS and name). The old pair (the checker's own lookup in src/proposal.rs: an execute bit, no extensions; the launcher's `Facts::find_on`: any file, PATHEXT) gives counterexamples to A: on Unix a file without an execute bit (the checker passes over it, the launcher takes it), on Windows p.exe alone (the checker sees nothing, the launcher starts it). Searching relative folders gives one to A (each caller's folder holds something else); dropping the execute bit gives one to R; adding PATHEXT to a name that has an extension (as find_on_exts did before it kept such a name as it is) gives one to N on Windows (p.exe.exe is picked, or p.exe is missed). Starting the name instead of the path it resolved (the OS looks it up again: on Unix execvp, which takes relative folders too; on Windows Rust's search, which adds .exe only) gives one to A on both

The model enumerates layouts rather than states: a lookup is a pure function of the PATH value
and the files, run once by the checker and once by the launcher. A relative folder (`.`, an
empty entry) leads to a different folder for each caller, so it has two views: what the
checker's current folder holds and what the launcher's holds. The name asked is an axis:
bare (p, with p.exe beside it) or with an extension (p.exe, with p.exe.exe beside it); a
folder's two entries are the name and the name with `.exe` added.

Limits: the files do not change between the check and the launch (that is the pin's work:
crates/cpt-client/src/pinned.rs hashes the bytes that run). An extension that reads a grant's
word and finds it with a lookup of its own is outside the model; cpt's own programs use
`find_on`. PATH itself is the caller's: the checker and the launcher are given the same
value. An extension grant names its programs by absolute path (a bare name is refused when it is
proposed); what that does when PATH changes after acceptance is grant_program_names.py. One extension (`.exe`) stands for PATHEXT's
four: each is tried the same way. Whether a name has an extension is Rust's
`Path::extension` (a leading dot alone, `.p`, is none), taken as given.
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


# The names asked: bare, and one that already has an extension.
NAMES = ("p", "p.exe")


def entry(kind, file, name="p"):
    """What a folder of `kind` holds under `file`, when `name` is asked: its two entries are
    the name itself and the name with `.exe` added."""
    own, added = kind
    return {name: own, name + ".exe": added}.get(file, "missing")


def has_extension(name):
    return "." in name.lstrip(".")


def regular(k):
    return k in ("noexec", "exec")


def runs(os_, k):
    return k == "exec" if os_ == "unix" else regular(k)


# The one lookup (find_on_exts): absolute folders only, extensions on Windows unless the name
# has one, a file the OS runs.
def find_on(os_, dirs, view, name="p", relative=False, exec_bit=True, keep_extension=True):
    exts = WINDOWS_EXTS if os_ == "windows" else ("",)
    if keep_extension and has_extension(name):
        exts = ("",)
    for i, (rel, seen_by_checker, seen_by_launcher) in enumerate(dirs):
        if rel and not relative:
            continue
        kind = seen_by_checker if view == "checker" else seen_by_launcher
        for ext in exts:
            k = entry(kind, name + ext, name)
            if (runs(os_, k) if exec_bit else regular(k)):
                return (i, view if rel else "abs", name + ext)
    return None


def new_pair(os_, dirs, name="p"):
    return find_on(os_, dirs, "checker", name), find_on(os_, dirs, "launcher", name)


# What it replaces: src/proposal.rs `program_on_path` and src/platform.rs `Facts::find_on`.
def old_pair(os_, dirs, name="p"):
    def checker():
        for i, (rel, k, _) in enumerate(dirs):
            e = entry(k, name, name)
            if (e == "exec") if os_ == "unix" else regular(e):
                return (i, "checker" if rel else "abs", name)
        return None

    def launcher():
        exts = WINDOWS_EXTS if os_ == "windows" else ("",)
        for i, (rel, _, k) in enumerate(dirs):
            for ext in exts:
                if regular(entry(k, name + ext, name)):
                    return (i, "launcher" if rel else "abs", name + ext)
        return None

    return checker(), launcher()


def relative_pair(os_, dirs, name="p"):
    return find_on(os_, dirs, "checker", name, relative=True), find_on(os_, dirs, "launcher", name, relative=True)


def any_file_pair(os_, dirs, name="p"):
    return find_on(os_, dirs, "checker", name, exec_bit=False), find_on(os_, dirs, "launcher", name, exec_bit=False)


# Before the fix: PATHEXT added to a name that already has an extension.
def extension_again_pair(os_, dirs, name="p"):
    return find_on(os_, dirs, "checker", name, keep_extension=False), find_on(os_, dirs, "launcher", name, keep_extension=False)


# Before every start went through `program`: the launcher checked with find_on, then gave
# Command::new the name, and the OS looked it up again in its own way.
def os_search_pair(os_, dirs, name="p"):
    def os_search():
        exts = (".exe",) if os_ == "windows" and not has_extension(name) else ("",)
        for i, (rel, _, k) in enumerate(dirs):
            for ext in exts:
                if runs(os_, entry(k, name + ext, name)):
                    return (i, "launcher" if rel else "abs", name + ext)
        return None

    return find_on(os_, dirs, "checker", name), os_search()


def named(os_, dirs, name):
    """N: what a name with an extension must pick: the first absolute folder's runnable file
    of exactly that name."""
    for i, (rel, k, _) in enumerate(dirs):
        if not rel and runs(os_, entry(k, name, name)):
            return (i, "abs", name)
    return None


def check(pair, os_, name="p"):
    """The first property that fails and its layout, or None; and the layouts seen."""
    n = 0
    for dirs in layouts():
        n += 1
        checked, launched = pair(os_, dirs, name)
        if has_extension(name) and launched != named(os_, dirs, name):
            return f"N: {name} is asked and the launcher picks {launched}, not {named(os_, dirs, name)}", dirs, n
        if checked != launched:
            return f"A: the checker picks {checked}, the launcher {launched}", dirs, n
        if launched is not None:
            i, where, file = launched
            if where == "launcher":
                return f"W: the launcher starts {file} in relative folder {i}, which the checker's folder does not decide", dirs, n
            kind = entry(dirs[i][2], file, name)
            if not runs(os_, kind):
                return f"R: the launcher picks {file} in folder {i}, a {kind} the OS does not run", dirs, n
    return None, None, n


def main():
    ok = True
    for os_ in ("unix", "windows"):
        for asked in NAMES:
            bad, dirs, n = check(new_pair, os_, asked)
            if bad:
                print(f"{os_}: find_on fails for {asked}: {bad} in {dirs}")
                ok = False
            else:
                print(f"{os_}: the one lookup holds A, R, W{' and N' if has_extension(asked) else ''} for {asked} in all {n} layouts")
        for name, pair in (("the old pair of lookups", old_pair), ("searching relative folders", relative_pair), ("any file, no execute bit", any_file_pair), ("starting the name, not the resolved path", os_search_pair)):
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
        # PATHEXT added again to p.exe: only Windows adds extensions, so only it can fail.
        bad, dirs, _ = check(extension_again_pair, os_, "p.exe")
        if os_ == "unix" and bad:
            print(f"{os_}: PATHEXT added to a name with an extension: unexpected {bad}")
            ok = False
        elif os_ == "windows" and not bad:
            print(f"{os_}: PATHEXT added to a name with an extension: no counterexample (expected one)")
            ok = False
        elif bad:
            print(f"  {os_}, PATHEXT added to a name with an extension: {bad}; layout {dirs}")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
