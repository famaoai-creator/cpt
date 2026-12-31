"""Where an operator's declaration of an external MCP client may have cpt write.

Code: src/mcp_clients.rs `path_ok`, `check_loc`, `load`; crates/cpt-adapter/src/external_clients.rs
  `join_rel`
Property: I (inside) a path that is accepted, joined to its folder, is a file strictly inside
  that folder, on Unix and on Windows; A (accepted) a declaration is used only as the person
  accepted it
Result: I holds for every string of up to 6 characters over a letter, '.', '/', '\\', ':' and a
  space (55987 strings), A for every pair of a file read and a file accepted. Without the
  refusal of '..', of '\\', of ':' or of names that end in a space or a dot, I has a
  counterexample; ignoring a file that waits gives one to A

Windows is taken at its worst: '/' and '\\' both part names, a name with a drive replaces the
folder, and the spaces and dots a name ends in are dropped, after which nothing left counts as
'..'.

Limits: links on the way are not followed here: a config that is a link is written where it
leads, and never with a token in it (src/external_setup.rs `install_mcp`). A folder that comes
from a client's own variable (`env`) is the person's, as for the bundled clients.
"""
import sys
from itertools import product

ALPHABET = "a./\\: "
RULES = ("dots", "backslash", "drive", "ends")


def accepted(rel, rules=RULES):
    """`path_ok`, less the rules left out."""
    if "\\" in rel and "backslash" in rules or ":" in rel and "drive" in rules:
        return False
    for name in rel.split("/"):
        if name == "" or name in (".", "..") and "dots" in rules:
            return False
        if name[-1] in " ." and "ends" in rules and name not in (".", ".."):
            return False
    return True


def lands(rel, windows):
    """The names below the folder, or None: outside it (or the folder itself)."""
    at = []
    for name in (rel.replace("\\", "/") if windows else rel).split("/"):
        if name == "":
            continue
        if windows:
            if ":" in name:
                return None
            if name not in (".", ".."):
                name = name.rstrip(" .") or ".."
        if name == ".":
            continue
        if name == "..":
            if not at:
                return None
            at.pop()
        else:
            at.append(name)
    return at or None


def outside(rules=RULES):
    """The shortest accepted path that is not inside its folder, and how many were tried."""
    n = 0
    for length in range(7):
        for chars in product(ALPHABET, repeat=length):
            rel = "".join(chars)
            n += 1
            if accepted(rel, rules) and (lands(rel, False) is None or lands(rel, True) is None):
                return rel, n
    return None, n


def used(read, person, ignore_waiting=False):
    """`load`: the declaration in use; "refused", or "bundled" where there is no file."""
    if read is None:
        return "bundled"
    if read != person:
        return "bundled" if ignore_waiting else "refused"
    return read


def not_as_accepted(ignore_waiting=False):
    for read, person in product((None, "x", "y"), repeat=2):
        got = used(read, person, ignore_waiting)
        # The person wrote where the client keeps its files: the bundled place is not it.
        if got in ("x", "y") and got != person or got == "bundled" and read is not None:
            return read, person, got
    return None


def main():
    bad, n = outside()
    print(f"I: {'holds for all' if bad is None else f'fails: {bad!r} in'} {n} strings")
    ok = bad is None
    for rule in RULES:
        found, _ = outside(tuple(r for r in RULES if r != rule))
        print(f"  without {rule}: {found!r}")
        ok &= found is not None
    bad = not_as_accepted()
    print(f"A: {'holds' if bad is None else f'fails: {bad}'}")
    found = not_as_accepted(ignore_waiting=True)
    print(f"  a waiting file ignored: {found}")
    sys.exit(0 if ok and bad is None and found is not None else 1)


if __name__ == "__main__":
    main()
