"""An index-driven kit upgrade applies exactly what was decided on, after it was decided.

Code: src/cli/matters.rs `cpt kit upgrade` (the index flow: newer_in_index, the decision,
fetch with expect, upgrade); src/kit/customize.rs newer_in_index (the newest past the
installed version, same index); src/kit/index.rs fetch (expect compared, verify_tree, screen)
Property: B (binding) what is applied is exactly the hash the decision's subject named —
a fetched artifact whose hash differs from the claimed one is never applied; O (ordering)
nothing is carried before the decision; N (newest) the version applied is the newest past
the installed one the index claims — never the same or an older one; C (current) nothing is
applied when the index claims nothing newer.
Result: holds in every reachable state, as the run prints them (an index claiming any
subset of versions, answering the fetch with the claimed artifact or a different one,
the person deciding or refusing). Mutations give counterexamples: applying without the
hash comparison (B), fetching before the decision (O), picking any claimed version rather
than the newest past the installed one (N: a downgrade is applied), upgrading anyway when
nothing is newer (C).

The index is adversarial: it may claim any versions with any hashes and answer the fetch
with any artifact. What upgrade then does inside the config (pins, drift, the pristine
rotation) is modelled in the customize tests, not here; the filter stage is modelled in
kit_index.py's screening part.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report

INSTALLED = 3
# The versions the index may claim, as a frozenset drawn from these.
VERSIONS = (2, 4, 5)


def model(carry_first=False, no_compare=False, any_version=False, upgrade_anyway=False):
    # (claimed frozenset of versions, pc, decided hash or None, carried hash or None,
    #  applied version or None, applied hash or None, bad)
    init = (frozenset(), "start", None, None, None, None, "")

    def actions(s):
        claimed, pc, decided, carried, av, ah, bad = s
        if bad:
            return []

        def st(**k):
            d = dict(claimed=claimed, pc=pc, decided=decided, carried=carried, av=av, ah=ah, bad=bad)
            d.update(k)
            return tuple(d[f] for f in ("claimed", "pc", "decided", "carried", "av", "ah", "bad"))

        out = []
        # the index claims what it claims (once, at the start: a search's answer)
        if pc == "start":
            for mask in range(1 << len(VERSIONS)):
                c = frozenset(v for i, v in enumerate(VERSIONS) if mask & (1 << i))
                out.append((f"I: claim {sorted(c)}", st(claimed=c, pc="searched")))
            return out
        # the pick: the newest past the installed one, or nothing
        if pc == "searched":
            newer = [v for v in claimed if v > INSTALLED]
            if not newer:
                if upgrade_anyway:
                    out.append(("U: upgrade anyway", st(pc="applied", av=INSTALLED, ah="h3", bad="C: upgraded though nothing is newer")))
                else:
                    out.append(("U: current, nothing to do", st(pc="done")))
                return out
            picks = [(any_version and v) or max(newer) for v in (newer if any_version else [max(newer)])]
            for v in sorted(set(picks)):
                why = ""
                if any_version and v != max(newer):
                    why = f"N: picked v{v} though v{max(newer)} is newer"
                if v <= INSTALLED:
                    why = f"N: picked v{v}, not past the installed v{INSTALLED}"
                out.append((f"U: pick v{v}", st(pc="picked", decided=f"h{v}", bad=why)))
            return out
        # the decision pins the claimed hash; then, and only then, the carry
        if pc == "picked":
            if carry_first:
                out.append(("U: carry first", st(pc="carried", carried="x", bad="O: carried before the decision")))
            else:
                out.append(("D: refuse", st(pc="done")))
                out.append(("D: decide", st(pc="decided")))
            return out
        if pc == "decided":
            # the index answers the fetch with the claimed artifact, or another one
            out.append(("F: the claimed artifact", st(pc="carried", carried=decided)))
            out.append(("F: another artifact", st(pc="carried", carried="forged")))
            return out
        if pc == "carried":
            if no_compare:
                out.append(("U: apply", st(pc="applied", av=int(decided[1]), ah=carried,
                                           bad="B: the carried artifact is not what was decided on" if carried != decided else "")))
                return out
            if carried == decided:
                out.append(("U: apply", st(pc="applied", av=int(decided[1]), ah=carried)))
            else:
                out.append(("U: mismatch, nothing applied", st(pc="done")))
            return out
        return out

    def invariant(s):
        claimed, pc, decided, carried, av, ah, bad = s
        if bad:
            return bad
        if pc == "applied":
            if ah != decided:
                return "B: applied what was not decided on"
            if av <= INSTALLED:
                return "N: applied a version not past the installed one"
            newer = [v for v in claimed if v > INSTALLED]
            if av != max(newer):
                return "N: applied a version but the newest"
        if carried is not None and decided is None and not carry_first:
            return "O: carried with no decision"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = report("as built", check(*model()))
    ok &= not report("no hash comparison (expect the forged artifact applied)", check(*model(no_compare=True)))
    ok &= not report("carry before deciding (expect a carry with no decision)", check(*model(carry_first=True)))
    ok &= not report("any claimed version (expect not the newest)", check(*model(any_version=True)))
    ok &= not report("upgrade anyway (expect an upgrade of nothing newer)", check(*model(upgrade_anyway=True)))
    sys.exit(0 if ok else 1)
