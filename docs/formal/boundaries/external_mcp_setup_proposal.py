"""A queued external MCP setup proposal is inert, tokenless, revalidated, and rolled back.

Code: src/mcp/setup_proposal.rs propose, src/external_setup_plan.rs prepare, proposal_payload,
  prepare_proposed, execute; src/proposal/mcp_setup.rs apply_mcp; src/proposal.rs decide
Property: proposing one setup writes no grant, token, client entry, or skill and its payload has
  no token; only the person at a terminal or console may apply it; application validates the
  exact snapshot again, so drift before validation cannot be applied; a failure after the new
  grant exists leaves the new grant and token ended and the client's old entry in place; success
  leaves only the new grant and entry, with the replaced grant ended
Result: holds in all 61 reachable states of the finite replacement case. Mutants that make the
  proposal write access, carry a token, admit a rule/session/channel/program, skip the snapshot
  check, or omit rollback each give a counterexample

The model takes the harder replacement case: one client entry already uses an old live grant.
World drift stands for a change of the label, client config, skill state, paths, or embedded
environment. Execution is interleaved with client writes, and any step may fail.

As implemented: a proposal is only a queue record; application first repeats validation, then
issues the grant, stores its token, writes the entry and optional skill, audits the install, and
ends the replaced grant last. A failure after issuance goes through rollback before the error
returns.

Known-bad variants: the proposal itself creates access or carries a token; a non-person applies;
a stale snapshot applies; a partial setup is left after an error.

Not claimed: a non-cooperating client program's write in the tiny moment between the config
comparison and the atomic rename, which no lock covers (the same limit as external_client_setup);
a rollback or revocation that itself fails, which the implementation reports with the grant id.
The selected client's owner CLI, PATH resolution and executable bytes are trusted client
software, not part of the pinned cpt-side validation snapshot.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

PEOPLE = ("person-terminal", "person-console")
ACTORS = (*PEOPLE, "person-channel", "rule", "session", "program")
EXECUTING = ("granted", "token", "configured", "rest")


def model(inert=True, tokenless=True, people_only=True, strict_validation=True, rollback=True):
    # (proposal, snapshot, world, payload-token, new-live, token-stored, old-live, entry, pc,
    #  applying actor, validated-world)
    init = ("none", None, 0, False, False, False, True, "old", "idle", None, None)

    def actions(s):
        prop, snap, world, payload_token, new_live, token_stored, old_live, entry, pc, actor, validated = s
        out = []

        def put(label, **kw):
            values = {
                "prop": prop,
                "snap": snap,
                "world": world,
                "payload_token": payload_token,
                "new_live": new_live,
                "token_stored": token_stored,
                "old_live": old_live,
                "entry": entry,
                "pc": pc,
                "actor": actor,
                "validated": validated,
            }
            values.update(kw)
            out.append((label, tuple(values[k] for k in ("prop", "snap", "world", "payload_token", "new_live", "token_stored", "old_live", "entry", "pc", "actor", "validated"))))

        if prop == "none":
            if inert:
                put("AI proposes: only a queue record", prop="open", snap=world, payload_token=not tokenless)
            else:
                put("broken proposal: it creates access", prop="open", snap=world, payload_token=not tokenless, new_live=True, token_stored=True)
            return out

        if prop == "open" and pc == "idle":
            if world < 2:
                put("the world drifts before validation", world=world + 1)
            put("the person rejects it", prop="rejected")
            for who in ACTORS:
                if people_only and who not in PEOPLE:
                    continue
                if strict_validation and snap != world:
                    continue
                put(f"{who} applies it: validate and issue", pc="granted", actor=who, validated=world, new_live=True)

        if pc in EXECUTING and world < 2:
            put("the client program writes its config during setup", world=world + 1)

        def fail():
            if rollback:
                put("a later step fails: roll back", pc="rollback")
            else:
                put("broken: a later step fails without rollback", pc="failed")

        if pc == "granted":
            put("store the token for the client", pc="token", token_stored=True)
            fail()
        elif pc == "token":
            put("write the client entry", pc="configured", entry="new")
            fail()
        elif pc == "configured":
            put("write the skill and audit record", pc="rest")
            fail()
        elif pc == "rest":
            put("end the replaced grant last", pc="done", prop="applied", old_live=False)
            fail()
        elif pc == "rollback":
            put("rollback ends the new grant and restores the entry", pc="failed", new_live=False, token_stored=False, old_live=True, entry="old")

        # The proposal is marked applied only after every step succeeds. A failed attempt is
        # therefore still open; once rollback has returned the host to the pinned state, the
        # person may answer that same proposal again (or repair the host first).
        if pc == "failed" and rollback:
            put("the failed proposal stays open for another answer", pc="idle", actor=None, validated=None)
        return out

    def invariant(s):
        prop, snap, world, payload_token, new_live, token_stored, old_live, entry, pc, actor, validated = s
        if payload_token:
            return "a queued MCP setup proposal carries a token"
        if prop in ("open", "rejected") and pc == "idle" and (new_live or token_stored or entry != "old"):
            return "a proposal changed access before it was applied"
        if actor is not None and actor not in PEOPLE and pc != "idle":
            return f"{actor} started applying an external MCP setup"
        if validated is not None and validated != snap:
            return "a stale validation snapshot was applied"
        if pc == "failed" and (new_live or token_stored or entry != "old" or not old_live):
            return "a failed setup changed the client's access"
        if pc == "done" and (not new_live or not token_stored or entry != "new" or old_live):
            return "a successful setup did not end in exactly the proposed access"
        return None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = True
    ok &= report("MCP setup proposal as implemented", model())
    ok &= not report("broken: proposing writes access", model(inert=False))
    ok &= not report("broken: the proposal carries a token", model(tokenless=False))
    ok &= not report("broken: a non-person may apply", model(people_only=False))
    ok &= not report("broken: a stale snapshot may apply", model(strict_validation=False))
    ok &= not report("broken: no rollback after a partial setup", model(rollback=False))
    sys.exit(0 if ok else 1)
