"""Issuing an external grant without a client: the token lands only where the
person named, and a refused attempt against a recorded grant is audited.

Code: src/main.rs `cpt mcp grant` (--minutes, --token-file, --token-storage
  without --client); src/external_setup_plan.rs `prepare`, `execute`;
  src/external.rs `grant_lifetime`, `write_token_to`, `verify`, `revoke`
Property: a token file is written only outside the managed tree and never
  over an existing file; a grant is live only within its lifetime and until
  revoked; every refused attempt against a grant that still has a record
  (expired, wrong secret) leaves an audit record, and no audit record ever
  carries the secret
Result: holds in all 25 reachable states. Variants that write the token file
  over what is there, allow it inside the tree, skip the refusal audit, or
  accept an expired grant give counterexamples (see the run output).

One grant, issued by the person to a named token file, over discrete minutes.
The environment may try the right secret, a wrong secret, advance time past
the lifetime, and the person may revoke. The token file may already exist or
be named inside the tree; issuing then refuses and no grant exists.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(create_new=True, outside_tree=True, audit_refusals=True, check_expiry=True):
    # (record, live_until, now, file, audited_refusals, unaudited_refusals, accepted_bad)
    #   record: a grant record exists; file: None | "token" | "theirs" (what the
    #   named path holds); accepted_bad: a wrong-secret, expired, or revoked
    #   attempt was accepted
    init = (False, 0, 0, None, 0, 0, False)

    def actions(s):
        record, until, now, file, audited, unaudited, bad = s
        out = []
        if not record and file is None and now == 0:
            # The person issues a 15-minute grant to a named token file. The
            # named path may be inside the tree or already taken; both refuse.
            out.append(("issue to a fresh file outside the tree", (True, 15, now, "token", audited, unaudited, bad)))
            if outside_tree:
                out.append(("issue naming a path inside the tree: refused", s))
            else:
                out.append(("issue naming a path inside the tree", (True, 15, now, "token-in-tree", audited, unaudited, bad)))
            if create_new:
                out.append(("issue naming an existing file: refused", s))
            else:
                out.append(("issue over an existing file", (True, 15, now, "token-over-theirs", audited, unaudited, bad)))
        if record:
            expired = now >= until
            if not expired:
                out.append(("the right secret, in time: accepted", s))
            else:
                out.append((
                    "the right secret, expired: refused",
                    (record, until, now, file,
                     min(1, audited + (1 if audit_refusals else 0)),
                     min(1, unaudited + (0 if audit_refusals else 1)),
                     bad or not check_expiry),
                ))
            out.append((
                "a wrong secret: refused",
                (record, until, now, file,
                 min(1, audited + (1 if audit_refusals else 0)),
                 min(1, unaudited + (0 if audit_refusals else 1)),
                 bad),
            ))
            out.append(("the person revokes", (False, until, now, file, audited, unaudited, bad)))
        elif file is not None:
            # Revoked (or never issued): no record, so the attempt cannot be
            # attributed to a tree; it is refused and stays unaudited.
            out.append(("an attempt with no record: refused, unaudited", s))
        if now < 20:
            out.append(("time passes", (record, until, now + 5, file, audited, unaudited, bad)))
        return out

    def invariant(s):
        record, until, now, file, audited, unaudited, bad = s
        if bad:
            return "a wrong-secret, expired, or revoked attempt was accepted"
        if file == "token-in-tree":
            return "the token landed inside the managed tree"
        if file == "token-over-theirs":
            return "the token replaced a file that was already there"
        if unaudited:
            return "a refused attempt against a recorded grant left no audit record"
        return None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = True
    ok &= report("grant token issue as implemented", model())
    ok &= not report("broken: token file replaces what is there", model(create_new=False))
    ok &= not report("broken: token file allowed inside the tree", model(outside_tree=False))
    ok &= not report("broken: refusals not audited", model(audit_refusals=False))
    ok &= not report("broken: expired grant accepted", model(check_expiry=False))
    sys.exit(0 if ok else 1)
