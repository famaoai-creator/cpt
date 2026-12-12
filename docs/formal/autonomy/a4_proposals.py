"""A4: a proposal is applied once, as proposed, and over nothing it did not see
(src/queue.rs answer, src/proposal.rs decide/policy_with/audited_ext_sha).

Model 1, policy proposals (the same holds for labels and extension grants: their check is a
sha256 of the file read before it is replaced). Two proposals p1, p2 add a rule each to the
policy; both were written against its version B. Three answerers: A and A' answer p1's
question at once (the terminal and the console), C answers p2's.
  claim   (queue lock) the question Open -> Answered, or refused (src/queue.rs answer)
  Before the fix, each its own step in src/proposal.rs decide:
    read    (proposals lock) the proposal, state Proposed?
    base    read autonomy.toml (policy_with), sha256 == base_sha256?
    write   write autonomy.toml.cpt-tmp, rename over autonomy.toml; audit policy-changed
    mark    (proposals lock) state Applied
  Fixed: read..mark in one step under the proposals lock.
  Invariants: O  a proposal is applied (written) at most once
              N  every rule audited as applied is in the policy (nothing lost)
  Mutation: no claim in the queue (two answers of one question both decide).

Model 2, a proposal changed after it was proposed: a writer of <state>/proposals.json
may change p's text at any time. decide checks the text it read against the sha256 the audit
log has for the proposal, and writes that same text. Extension grants were checked so from
the start; label and policy proposals are since 2026-12-12 (the "proposed" audit event).
  Invariant: T  the text written is the text audited when it was proposed.
  Mutations: the text written is read again after the check (check and write on two reads);
             no check at all (label and policy before the fix).
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

ANSWERERS = (("A", "p1"), ("A'", "p1"), ("C", "p2"))
RULE = {"p1": "r1", "p2": "r2"}


def policy_model(fixed=True, claim=True):
    # state: (policy (frozenset of rules; empty = version B), version, questions (open set),
    #         states {p: Proposed/Applied}, writes (tuple of p), audited (tuple of p), pcs, seen)
    init = (frozenset(), 0, frozenset({"p1", "p2"}), (("p1", "P"), ("p2", "P")), (), (), ("claim",) * 3, (None,) * 3)

    def actions(s):
        policy, ver, open_q, states, writes, audited, pcs, seen = s
        st = dict(states)
        out = []
        for k, (who, p) in enumerate(ANSWERERS):
            pc = pcs[k]

            def go(new_pc, *, policy=policy, ver=ver, open_q=open_q, st=st, writes=writes, audited=audited, sv=None, label):
                pcs2 = pcs[:k] + (new_pc,) + pcs[k + 1:]
                seen2 = seen[:k] + ((sv if sv is not None else seen[k]),) + seen[k + 1:]
                out.append((f"{who}({p}): {label}", (policy, ver, open_q, tuple(sorted(st.items())), writes, audited, pcs2, seen2)))

            if pc == "claim":
                if not claim:
                    go("read", label="answers (no claim)")
                elif p in open_q:
                    go("read", open_q=open_q - {p}, label="claim: Answered")
                else:
                    go("done", label="claim: not open, refused")
            elif fixed and pc == "read":
                # one step under the proposals lock
                if st[p] != "P":
                    go("done", label="decide: already applied, refused")
                elif ver != 0:
                    go("done", label="decide: the policy changed since, refused")
                else:
                    st2 = dict(st, **{p: "A"})
                    go("done", policy=policy | {RULE[p]}, ver=ver + 1, st=st2, writes=writes + (p,), audited=audited + (p,), label="decide: checked, written, marked (one lock)")
            elif pc == "read":
                if st[p] != "P":
                    go("done", label="read: already applied, refused")
                else:
                    go("base", label="read: Proposed")
            elif pc == "base":
                if ver != 0:
                    go("done", label="base: the policy changed since, refused")
                else:
                    go("write", sv=(policy, ver), label="base: read B, sha256 holds")
            elif pc == "write":
                before, _ = seen[k]
                go("mark", policy=before | {RULE[p]}, ver=ver + 1, writes=writes + (p,), audited=audited + (p,), label="write: rename over autonomy.toml, audited")
            elif pc == "mark":
                st2 = dict(st, **{p: "A"})
                go("done", st=st2, label="mark: Applied")
        return out

    def invariant(s):
        policy, ver, open_q, states, writes, audited, pcs, seen = s
        for p in RULE:
            if writes.count(p) > 1:
                return f"O: {p} applied {writes.count(p)} times"
        for p in audited:
            if RULE[p] not in policy:
                return f"N: {p} audited as applied, {RULE[p]} not in the policy (lost)"
        return None

    return init, actions, invariant


def ext_model(reread=False, check=True):
    # state: (store_text, audited_text, pc, read_text, written)
    # The same shape covers label and policy proposals since 2026-12-12: their decide checks
    # the text against the sha256 audited when proposed, in the same locked read.
    init = ("T", "T", "read", None, None)

    def actions(s):
        store, audited, pc, read, written = s
        out = []
        if store == "T":
            out.append(("W: changes p's text in proposals.json", ("T'", audited, pc, read, written)))
        if store == "T'":
            out.append(("W: puts p's text back", ("T", audited, pc, read, written)))
        if pc == "read":
            out.append(("decide: read p (locked)", (store, audited, "check", store, written)))
        elif pc == "check":
            if check and read != audited:
                out.append(("decide: sha256 is not the audited one, refused", (store, audited, "done", read, written)))
            else:
                out.append(("decide: sha256 holds" if check else "decide: no check", (store, audited, "write", read, written)))
        elif pc == "write":
            text = store if reread else read
            out.append(("decide: write the grant, accept it", (store, audited, "done", read, text)))
        return out

    def invariant(s):
        store, audited, pc, read, written = s
        if written is not None and written != audited:
            return f"T: wrote {written}, the audit has {audited}"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("A4 proposals: applied once, as proposed, over nothing unseen")
    ok &= not report("before the fix (expect N: one policy proposal overwrites the other)", check(*policy_model(fixed=False)))
    ok &= not report("mutation: no claim in the queue (expect O)", check(*policy_model(fixed=False, claim=False)))
    ok &= report("as fixed: O, N", check(*policy_model(fixed=True)))
    ok &= report("as fixed, even without the queue's claim: O, N", check(*policy_model(fixed=True, claim=False)))
    ok &= report("extension grant as merged: T", check(*ext_model()))
    ok &= not report("mutation: the text read again after the check (expect T)", check(*ext_model(reread=True)))
    ok &= report("label and policy proposals as fixed: T", check(*ext_model()))
    ok &= not report("label and policy before the fix: no check (expect T)", check(*ext_model(check=False)))
    sys.exit(0 if ok else 1)
