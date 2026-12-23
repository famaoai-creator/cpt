"""Setting up and removing an external MCP client: no access is left that nobody was told of.

Code: src/main.rs `cpt mcp grant --client`, `cpt mcp uninstall`; src/external_setup.rs
  `install_mcp`, `undo_mcp`, `uninstall_mcp`, `edit_config`; src/external.rs `revoke`
Property: a setup that ends with an error leaves its grant ended and the client's old entry in
  place; one that succeeds leaves only the new grant; an uninstall ends the grant of the entry
  it removes; what the client's own program wrote to its config is never lost
Result: holds in all 32 reachable states. Without the late rollback, the end of the replaced
  grant, the end of the removed entry's grant, or the comparison there is a counterexample (4 or
  5 steps)

One client has an entry with a live grant. The person renews it (a new grant, the entry, then
the skill and the audit record, then the old grant's end) or uninstalls it. Every step of the
setup may fail, and the client's own program, which does not take cpt's lock, may write its
config between cpt's read and cpt's write.

As implemented: any error after the grant revokes it and takes the entry back; the old grant is
revoked last; the config is written only over the text that was read, else read again.

Known-bad variants: the rollback only for the config's own errors; the replaced grant left; the
grant left at uninstall; the config written without comparing it.

Not claimed: cpt killed in the middle; a rollback that itself fails (reported with the grant's
id); the moment between the comparison and the rename, which no lock covers.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def model(roll_back_late=True, end_old=True, end_removed=True, compare=True):
    # (pc, old_live, new_live, entry, theirs, read, left, lost)
    #   entry: whose grant the client's entry has; theirs: the version of the rest of the config,
    #   written by the client's program; read: the version cpt read; left: writes still to come
    #   lost: a write of the client's program was overwritten
    init = ("start", True, False, "old", 0, None, 1, False)

    def actions(s):
        pc, old, new, entry, theirs, read, left, lost = s
        out = []
        if left and pc not in ("done", "failed", "removed"):
            out.append(("the client writes its config", (pc, old, new, entry, theirs + 1, read, left - 1, lost)))
        if pc == "start":
            out.append(("renew: a new grant", ("read", old, True, entry, theirs, read, left, lost)))
            out.append(("uninstall", ("un-read", old, new, entry, theirs, read, left, lost)))
        elif pc in ("read", "un-read"):
            out.append(("cpt reads the config", ("write" if pc == "read" else "un-write", old, new, entry, theirs, theirs, left, lost)))
            if pc == "read":
                out.append(("the config cannot be used", ("failed", old, False, entry, theirs, read, left, lost)))
        elif pc in ("write", "un-write"):
            back, on, put = ("read", "rest", "new") if pc == "write" else ("un-read", "un-end", None)
            if compare and read != theirs:
                out.append(("it changed: read again", (back, old, new, entry, theirs, None, left, lost)))
            else:
                out.append(("cpt writes the config", (on, old, new, put, theirs, read, left, lost or read != theirs)))
        elif pc == "rest":
            out.append(("the skill and the record are written", ("end-old", old, new, entry, theirs, read, left, lost)))
            if roll_back_late:
                out.append(("the skill or the record fails: rolled back", ("failed", old, False, "old", theirs, read, left, lost)))
            else:
                out.append(("the skill or the record fails", ("failed", old, new, entry, theirs, read, left, lost)))
        elif pc == "end-old":
            out.append(("the old grant ends", ("done", old and not end_old, new, entry, theirs, read, left, lost)))
        elif pc == "un-end":
            out.append(("the entry's grant ends", ("removed", old and not end_removed, new, entry, theirs, read, left, lost)))
        return out

    def invariant(s):
        pc, old, new, entry, _, _, _, lost = s
        if lost:
            return "what the client's program wrote was lost"
        if pc == "failed" and (new or entry != "old" or not old):
            return "a failed setup changed the client's access"
        if pc == "done" and (old or not new or entry != "new"):
            return "a grant without an entry is still live"
        if pc == "removed" and (old or new or entry is not None):
            return "an uninstalled client still has access"
        return None

    return check(init, actions, invariant)


if __name__ == "__main__":
    ok = True
    ok &= report("external client setup as implemented", model())
    ok &= not report("broken: late errors not rolled back", model(roll_back_late=False))
    ok &= not report("broken: the replaced grant left", model(end_old=False))
    ok &= not report("broken: the grant left at uninstall", model(end_removed=False))
    ok &= not report("broken: the config not compared", model(compare=False))
    sys.exit(0 if ok else 1)
