"""A proposed definition: applied once, by the person or a live define rule of its compartment, over the version it was written against, never from another compartment's information.

Code: src/proposal.rs `propose_def`, `decide` (What::Def, the `policy:` name), `audited`; src/cli/defs.rs `def_cmd` ("propose", "apply": `person_or_rule` with decision `define`); src/proposal.rs `propose_def` (`origin::of_session`); src/defs.rs `put` (`Put::Change { was }`)
Property: A (authority) a proposed definition is written only by the person or by a live `define` rule of its compartment: never by a session, a rule of another compartment, or a rule in the shadow; O (once) each proposal is written at most once; N (nothing unseen) it is written only over the version it was proposed against; I (isolation) no definition is written from a proposal of a session that read another compartment's information
Result: holds in all 345 reachable states (a clean and a tainted session proposing; the person editing the definition and answering in the queue; a program under each kind of rule and a session both running `cpt def apply`, interleaved). Mutations give counterexamples: a `policy:` name of another compartment's rule taken (A, 2 steps); no base check (N, 3 steps); the check and the write in two steps outside the proposals lock (N, 4 steps: the person changes the definition between them); no origin check in `propose_def` (I, 3 steps)

Processes, interleaved at every step:
  T   a session of company-b that read company-c's information proposes p2 (`propose_def`)
      refused by its origin; a clean session's proposal p1 is there from the start (version 0)
  P   the person: changes the definition once (`cpt def change`, version + 1), and answers p1
      apply in the queue
  R   a program runs `cpt def apply p1` under one of: a live define rule for company-b, a live
      rule for company-c only, a rule in the shadow, no rule; the host asks the rule
      (`person_or_rule`) and passes its `policy:` name only when it is live for company-b
  R2  the same for p2, if it was proposed
  X   a session runs `cpt def apply p1`: refused before anything (a session never does it)
  decide  under the proposals lock and the compartment lock for writes, one step: Proposed?, the definition's version is the
          proposal's base? (`defs::put` with `was`), write, mark Applied
Not modelled: the filters at apply (a separate check that only refuses), the queue's own claim
(A4 shows decide is safe without it), the audit match of the stored record (A4 model 2).
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
from explore import check, report  # noqa: E402

RULES = ("live-b", "live-c", "shadow-b", "none")


def model(any_policy=False, no_base=False, split=False, no_origin=False):
    # (version, proposals ((id, state, base, tainted), ...), writes ((proposal, who, base, at, tainted), ...),
    #  rule, pcs {actor: pc}, seen {actor: (state, base) read before the write when split})
    init = (0, (("p1", "P", 0, False),), (), None, (("T", "start"), ("P", "start"), ("R", "start"), ("R2", "start"), ("X", "start")), ())

    def actions(s):
        ver, props, writes, rule, pcs, seen = s
        props_d = {p: (st, b, t) for p, st, b, t in props}
        pcs_d = dict(pcs)
        seen_d = dict(seen)
        out = []

        def st(label, ver=ver, props_d=props_d, writes=writes, rule=rule, pcs_d=pcs_d, seen_d=seen_d):
            pr = tuple(sorted((p, *v) for p, v in props_d.items()))
            out.append((label, (ver, pr, writes, rule, tuple(sorted(pcs_d.items())), tuple(sorted(seen_d.items())))))

        def go(actor, pc, **k):
            return dict(pcs_d, **{actor: pc})

        def decide(actor, p, who, label):
            # The step under the proposals lock (fixed), or its two halves (split).
            if p not in props_d:
                st(f"{label}: no such proposal", pcs_d=go(actor, "done"))
                return
            state, base, tainted = props_d[p]
            if not split:
                if state != "P":
                    st(f"{label}: already applied, refused", pcs_d=go(actor, "done"))
                elif not no_base and base != ver:
                    st(f"{label}: changed since, refused", pcs_d=go(actor, "done"))
                else:
                    w = writes + ((p, who, base, ver, tainted),)
                    st(f"{label}: checked, written, marked (one lock)", ver=ver + 1, props_d=dict(props_d, **{p: ("A", base, tainted)}), writes=w, pcs_d=go(actor, "done"))
                return
            pc = pcs_d[actor]
            if pc != "write":
                if state != "P" or (not no_base and base != ver):
                    st(f"{label}: refused", pcs_d=go(actor, "done"))
                else:
                    st(f"{label}: read Proposed, base matches", pcs_d=go(actor, "write"), seen_d=dict(seen_d, **{actor: (p, who)}))
            else:
                p, who = seen_d[actor]
                state, base, tainted = props_d[p]
                w = writes + ((p, who, base, ver, tainted),)
                st(f"{label}: write, mark", ver=ver + 1, props_d=dict(props_d, **{p: ("A", base, tainted)}), writes=w, pcs_d=go(actor, "done"))

        if rule is None:
            for r in RULES:
                st(f"the policy: {r}", rule=r)
            return out
        # T: the tainted session proposes p2.
        if pcs_d["T"] == "start":
            if no_origin:
                st("T: proposes p2 (no origin check)", props_d=dict(props_d, p2=("P", ver, True)), pcs_d=go("T", "done"))
            else:
                st("T: propose_def refused: it read company-c", pcs_d=go("T", "done"))
        # P: edits once, then answers p1 apply.
        if pcs_d["P"] == "start":
            st("P: cpt def change", ver=ver + 1, pcs_d=go("P", "answer"))
            st("P: answers", pcs_d=go("P", "answer"))
        if pcs_d["P"] in ("answer", "write"):
            decide("P", "p1", "person", "P apply p1")
        # R / R2: a program under the rule.
        for actor, p in (("R", "p1"), ("R2", "p2")):
            if pcs_d[actor] in ("start", "write"):
                if pcs_d[actor] == "start" and rule != "live-b" and not (any_policy and rule == "live-c"):
                    st(f"{actor}: person_or_rule refused ({rule})", pcs_d=go(actor, "done"))
                else:
                    decide(actor, p, f"rule:{rule}", f"{actor} apply {p}")
        # X: a session.
        if pcs_d["X"] == "start":
            st("X: a session never does it", pcs_d=go("X", "done"))
        return out

    def invariant(s):
        ver, props, writes, rule, pcs, seen = s
        for p, who, base, at, tainted in writes:
            if who not in ("person", "rule:live-b"):
                return f"A: {p} written by {who}"
            if base != at:
                return f"N: {p} written over version {at}, proposed against {base}"
            if tainted:
                return f"I: {p} came from a session that read company-c"
        for p in ("p1", "p2"):
            n = sum(1 for w in writes if w[0] == p)
            if n > 1:
                return f"O: {p} written {n} times"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A proposed definition: by the person or company-b's live define rule, once, over what it saw, never from company-c")
    ok &= report("as written: A, O, N, I", check(*model()))
    ok &= not report("the core takes any policy: name (expect A)", check(*model(any_policy=True)))
    ok &= not report("no base check (expect N)", check(*model(no_base=True)))
    ok &= not report("check and write outside one lock (expect N)", check(*model(split=True)))
    ok &= not report("no origin check in propose_def (expect I)", check(*model(no_origin=True)))
    sys.exit(0 if ok else 1)
