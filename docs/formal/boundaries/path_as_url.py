"""A file tool's path written as a URL: the file judged is the file opened.

Code: src/hook.rs `written_as_url`, `tool_call` (a path that is a URL is refused before it is
joined to the session's folder)
Property: J (judged) for every spelling of a path the hook lets through, the file it judged is
the file the agent opens, whether the agent reads URLs or takes the text as a path; N (names)
a spelling that is no URL is not refused for its form: a name with a colon in it, a Windows
drive
Result: holds for all 720 spellings (a leading space or none, 6 schemes, 5 separators, 3
targets, 2 session folders, 2 kinds of agent). The old hook, which joined every path to the
session's folder, gives a counterexample to J: file:///t/a/x is judged as /t/b/file:/t/a/x,
in the session's folder, and Grok Build 2.0.31 opens /t/a/x. So does a check of `file://`
alone (file:/t/a/x), one of lower case alone (FILE://) and one that does not trim (a leading
space). Refusing any colon gives one to N (note:1.txt)

The model enumerates spellings rather than states: the judgement and the opening are pure
functions of the text and the session's folder. An agent that reads URLs is taken at its
widest: it trims leading spaces, takes a scheme of two letters or more in any case, `file:`
with no slash too, and opens the path part, without the host, whatever the scheme is.

Limits: links are resolved after this check and are outside the model, as are `~` (refused
beside it) and a URL inside a search pattern (measured: Grok finds nothing for it). The
agents' own ways of reading a URL were measured for Grok Build only; for the others the
refusal does not depend on them.
"""
import posixpath
import re
import sys
from itertools import product

LEADS = ("", " ")
SCHEMES = ("", "file", "FILE", "vscode-remote", "note", "C")
SEPARATORS = ("", ":", ":/", "://", ":\\")
# Another compartment's file, the session's own, and a name relative to its folder.
TARGETS = ("/t/a/x", "/t/b/x", "1.txt")
FOLDERS = ("/t/b", "/t/b/work")
AGENTS = ("reads URLs", "takes text")


def spellings():
    for lead, scheme, sep, target in product(LEADS, SCHEMES, SEPARATORS, TARGETS):
        yield lead + scheme + sep + target


def join(folder, p):
    return posixpath.normpath(posixpath.join(folder, p))


def url(p):
    """The scheme and the rest of `p` as an agent that reads URLs takes it, or None."""
    m = re.match(r"^\s*([A-Za-z][A-Za-z0-9+.-]+):(.*)$", p)
    if m and (m[2][:1] in ("/", "\\") or m[1].lower() == "file"):
        return m[1], m[2]
    return None


def opened(agent, folder, p):
    if agent == "reads URLs" and url(p):
        rest = url(p)[1].replace("\\", "/")
        return posixpath.normpath("/" + rest.lstrip("/"))
    return join(folder, p)


# written_as_url: the text up to the first colon is a scheme.
def new(p):
    scheme, colon, rest = p.lstrip().partition(":")
    return bool(
        colon
        and len(scheme) > 1
        and scheme[0].isalpha()
        and all(c.isalnum() or c in "+-." for c in scheme)
        and (rest[:1] in ("/", "\\") or scheme.lower() == "file")
    )


VARIANTS = {
    "every path joined to the folder (before the fix)": lambda p: False,
    "only file://": lambda p: p.lstrip().lower().startswith("file://"),
    "only lower case": lambda p: new(p) and p.lstrip().partition(":")[0].islower(),
    "no trimming": lambda p: new(p) and not p.startswith(" "),
    "any colon": lambda p: ":" in p,
}


def check(refused):
    """The first property that fails and where, or None; and the cases seen."""
    n = 0
    for p, folder, agent in product(spellings(), FOLDERS, AGENTS):
        n += 1
        if refused(p):
            if not url(p):
                return f"N: {p!r} is no URL and is refused for its form", n
            continue
        judged, got = join(folder, p), opened(agent, folder, p)
        if judged != got:
            return f"J: {p!r} in {folder} is judged as {judged}, and an agent that {agent} opens {got}", n
    return None, n


def main():
    bad, n = check(new)
    print(f"written_as_url: {bad}" if bad else f"written_as_url: J and N hold in all {n} cases")
    ok = bad is None
    for name, refused in VARIANTS.items():
        bad, _ = check(refused)
        print(f"  {name}: {bad or 'no counterexample (expected one)'}")
        ok = ok and bad is not None
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
