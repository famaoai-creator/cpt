"""The one wildcard of permissions: every pattern that decides access means the same.

Code: crates/cpt-core/src/pattern.rs `Pattern::parse`, `Pattern::operation`, `matches`, `matches_operation`; its users src/connect.rs `reads_tool`, `tool_patterns`, `Connections::parse` (reads, effects, confirm), src/act.rs `effect_of`, src/hook.rs (confirm), src/autonomy/load.rs `load`, src/autonomy/matching.rs `names_what`, `matches` (what, act tools), src/kit.rs (effects cover a process's tools), crates/cpt-work/src/process.rs `by_matches`, `by_ok`
Property: P (preserved) a pattern its loader takes answers for every name as the old matcher of that place did; W (never wider) no pattern takes a name the old matcher of its place did not; R (refused, not changed) a pattern whose answer changed for some name is refused by its loader; X (explicit) no wildcard takes an operation only its name takes (OPT_IN); K (kit) the kit's check that an effect covers a tool answers as the effect lookup at run time; C (confirm) a pattern that is none in a launch's confirm keeps the person deciding
Result: holds for every pattern and name of up to 4 characters from a, A and * (121 patterns x 121 names, in each of the places). Mutations give counterexamples: what takes "*<end>" (W: "*a" takes the operation "a", where it named only "*a"), the kit check as it was (K: it refused the effect "*a" that covers the tool "a" at run time), the hook without its confirm guard (C: a launch's "" lets the hook answer for "a")

Before the change there were two matchers: `connect::reads_tool` (tools: a name, `<start>*`,
`*<end>`; a `*` elsewhere was read literally, `**` as "starts with a literal *") and
`cpt_core::matches_operation` (what, by the same rule as a process's `by`: a name or
`<start>*`; `*<end>` was the name itself; explicit_only took the name only). The kit check
had a third (`trim_end_matches('*')`). They disagreed on `*<end>` (suffix for tools, the
literal name for what) and on `a**` (kit: prefix "a", tools: prefix "a*").

The unified matcher takes a name, `*`, `<start>*` or `*<end>`; anything else (empty, `**`, a
`*` in the middle, two) takes nothing, and every loader refuses it with the fix. `what` takes
no `*<end>` (it named the literal operation before; taking a suffix now would widen a rule
silently), and its loader refuses it. Case counts everywhere. The model enumerates the
patterns and names, not states: matching is a pure function, and the loader runs once per
file before any decision (a config that fails to load decides nothing).

Limits: names are modelled over three letters; real names are longer but the matcher only
looks at the start, the end and the `*`. Launch records written before the change are read
with the unified matcher; their patterns were checked by the old loaders only, which is why
C is a property (the hook's guard) and why W must hold for patterns no loader takes.
"""
import sys
from itertools import product

ALPHABET = "aA*"


def words(n):
    return ["".join(w) for k in range(n + 1) for w in product(ALPHABET, repeat=k)]


# The old matchers, as they were written.
def old_reads_tool(p, tool):
    if p.endswith("*"):
        return tool.startswith(p[:-1])
    if p.startswith("*"):
        return tool.endswith(p[1:])
    return p == tool


def old_matches_operation(p, op, explicit_only):
    return p == op or (not explicit_only and p.endswith("*") and op.startswith(p[:-1]))


def old_kit_covers(p, tool):
    return p == tool or (p.endswith("*") and tool.startswith(p.rstrip("*")))


def old_by_matches(by, who):
    return who.startswith(by[:-1]) if by.endswith("*") else who == by


# The unified matcher (crates/cpt-core/src/pattern.rs).
def parse(p, suffix=True):
    """("any"|"exact"|"prefix"|"suffix", text), or None when it is no pattern."""
    if p == "":
        return None
    if p == "*":
        return ("any", "")
    if p.endswith("*"):
        kind, inner = "prefix", p[:-1]
    elif p.startswith("*"):
        kind, inner = "suffix", p[1:]
    else:
        kind, inner = "exact", p
    if "*" in inner or (kind == "suffix" and not suffix):
        return None
    return (kind, inner)


def take(parsed, name):
    kind, t = parsed
    return {"any": True, "exact": name == t, "prefix": name.startswith(t), "suffix": name.endswith(t)}[kind]


def matches(p, name, suffix=True):
    parsed = parse(p, suffix)
    return parsed is not None and take(parsed, name)


def matches_operation(p, op, explicit_only, suffix=False):
    parsed = parse(p, suffix)
    if parsed is None:
        return False
    if parsed[0] == "exact":
        return parsed[1] == op
    return not explicit_only and take(parsed, op)


def by_ok(by):
    kind, colon, ident = by.partition(":")
    return bool(colon) and kind == "k" and ident != "" and parse(by) is not None and parse(by)[0] in ("exact", "prefix")


def check(what_suffix=False, kit_trims=False, no_confirm_guard=False):
    """The first broken property, as (name, pattern, name), or None."""
    pats, names = words(4), words(4)
    for p in pats:
        tool_loads = parse(p) is not None
        what_loads = parse(p, suffix=what_suffix) is not None
        for n in names:
            # Tools: connections.toml reads / effects / confirm, an act rule's tools.
            new, old = matches(p, n), old_reads_tool(p, n)
            if new and not old:
                return ("W tools", p, n)
            if tool_loads and new != old:
                return ("P/R tools", p, n)
            # Operations: a rule's what, with and without explicit_only.
            for explicit in (False, True):
                new = matches_operation(p, n, explicit, suffix=what_suffix)
                old = old_matches_operation(p, n, explicit)
                if new and not old:
                    return ("W what" if what_loads else "W what (refused)", p, n)
                if what_loads and not (explicit and "*" in p) and new != old:
                    return ("P/R what", p, n)
                if explicit and new and parse(p, what_suffix)[0] != "exact":
                    return ("X", p, n)
            # Kit: an effect covers a process's tool as effect_of finds it at run time.
            covers = old_kit_covers(p, n) if kit_trims else matches(p, n)
            if tool_loads and covers != matches(p, n):
                return ("K", p, n)
            # Confirm from a launch record: a pattern that is none keeps the person deciding.
            person_decides = (not no_confirm_guard and not tool_loads) or matches(p, n)
            if not tool_loads and n and not person_decides:
                return ("C", p, n)
    # A process's `by`: kind:id, a `*` only at the end.
    for ident in words(3):
        by = f"k:{ident}"
        for w in words(3):
            who = f"k:{w}"
            if by_ok(by) and matches(by, who) != old_by_matches(by, who):
                return ("P by", by, who)
    return None


if __name__ == "__main__":
    ok = True
    r = check()
    print(f"  {'OK  ' if r is None else 'FAIL'} unified matcher: P, W, R, X, K, C, by: {r or 'hold for 121 x 121 pattern-name pairs in each place'}")
    ok &= r is None
    for name, kw in (
        ("what takes *<end>", {"what_suffix": True}),
        ("the kit trims every trailing *", {"kit_trims": True}),
        ("the hook drops its confirm guard", {"no_confirm_guard": True}),
    ):
        r = check(**kw)
        print(f"  {'OK  ' if r else 'FAIL'} mutation: {name}: {r and 'counterexample ' + repr(r)}")
        ok &= r is not None
    sys.exit(0 if ok else 1)
