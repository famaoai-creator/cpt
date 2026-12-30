"""Which extension a program uses for a contract (`cpt ext resolve`), or the one reason it uses none.

Code: crates/cpt-services/src/uses.rs `resolve`; src/ext/uses.rs `resolve`, `check`, `wanted` (what the
  person accepted, and whether a program is the one pinned)
Property: G (granted) ready only when both registrations are accepted, both are for the
  compartment, the program is the pinned one and exactly one provider is meant; Q (quiet)
  not-declared and absent, the two answers that may pass without a word, only when the
  declaration is not there; K (kept) what becomes of a provider (accepted or not, its program
  changed) never makes another one ready in its place
Result: holds for all 3456 worlds: a program that is accepted or not, declares the use or not,
  names no provider or either of two, and is for the compartment or not; and two extensions,
  each of which provides the contract or not, is for the compartment or not, is accepted or
  not, and has the pinned program or not. Leaving out the providers that cannot be used
  before settling which one is meant breaks K; taking a waiting provider for no provider
  breaks Q; not asking whether the program's file is accepted, or whether the provider's is,
  breaks G; choosing the first of two breaks G

It enumerates rather than steps: an answer is one function of the files as they were read, and
each registration's acceptance is asked of the very bytes that were parsed.

Not claimed: that nothing changes between the answer and the run. The program that runs is the
pinned one all the same (docs/formal/pinned_copy.py); a registration withdrawn in between
counts from the next answer.
"""
import sys
from itertools import product

NAMES = ("voice", "cloud")


def resolve(consumer, providers, settle_first=True, tell_waiting=True, own=True, theirs=True, one=True):
    """(state, provider). consumer: accepted, declares, named, here; a provider: provides,
    here, accepted, pinned."""
    c_accepted, declares, named, c_here = consumer
    if own and not c_accepted:
        return "not-accepted", None
    if not declares:
        return "not-declared", None
    found = [(n, p) for n, p in zip(NAMES, providers) if p[0] and named in (None, n)]
    if not settle_first:
        found = [(n, p) for n, p in found if p[2] and p[3]] or found
    if not tell_waiting:
        found = [(n, p) for n, p in found if p[2]]
    if not found:
        return "absent", None
    here = [(n, p) for n, p in found if c_here and p[1]]
    if not here:
        return "out-of-scope", None
    if one and len(here) > 1:
        return "ambiguous", None
    name, (_, _, accepted, pinned) = here[0]
    if theirs and not accepted:
        return "not-accepted", name
    return ("ready", name) if pinned else ("changed", name)


BOOL = (False, True)


def worlds():
    consumers = [(a, d, n, h) for a, d, n, h in product(BOOL, BOOL, (None,) + NAMES, BOOL)]
    # A provider that does not provide the contract is one world, accepted or not.
    provider = [(True, h, a, p) for h, a, p in product(BOOL, repeat=3)] + [(False, h, a, True) for h, a in product(BOOL, repeat=2)]
    return [(c, (x, y)) for c, x, y in product(consumers, provider, provider)]


def violations(world, **broken):
    """Which of G, Q and K the answer of `world` breaks."""
    out = set()
    consumer, providers = world
    c_accepted, declares, named, c_here = consumer
    state, name = resolve(consumer, providers, **broken)
    meant = [n for n, p in zip(NAMES, providers) if p[0] and p[1] and named in (None, n)]
    if state == "ready":
        _, here, accepted, pinned = providers[NAMES.index(name)]
        if not (c_accepted and declares and c_here and here and accepted and pinned and meant == [name]):
            out.add("G")
    if state == "not-declared" and declares:
        out.add("Q")
    if state == "absent" and any(p[0] and named in (None, n) for n, p in zip(NAMES, providers)):
        out.add("Q")
    # K: the same declarations, with another standing of each provider.
    if state == "ready":
        for standing in product(product(BOOL, repeat=2), repeat=2):
            other = tuple((p[0], p[1]) + s for p, s in zip(providers, standing))
            again, who = resolve(consumer, other, **broken)
            if again == "ready" and who != name:
                out.add("K")
    return out


def run(label, expect, **broken):
    all_worlds = worlds()
    found = sorted(set().union(*(violations(w, **broken) for w in all_worlds)))
    ok = (expect in found) if expect else not found
    print(f"  {'OK  ' if ok else 'FAIL'} {label}: {len(all_worlds)} worlds, " + (f"breaks {', '.join(found)}" if found else "G, Q and K hold"))
    return ok


if __name__ == "__main__":
    good = run("as implemented", None)
    good &= run("broken: unusable providers left out first", "K", settle_first=False)
    good &= run("broken: a waiting provider taken for none", "Q", tell_waiting=False)
    good &= run("broken: the program's own file not asked for", "G", own=False)
    good &= run("broken: the provider's file not asked for", "G", theirs=False)
    good &= run("broken: the first of two chosen", "G", one=False)
    sys.exit(0 if good else 1)
