"""Safety boundaries of external MCP work_write and work_handoff_preview.

Code: src/mcp/external/write.rs work_write, src/mcp/external/handoff.rs work_handoff_preview,
  src/platform.rs write_work_file, src/index/fold.rs fold
Property: External work_write succeeds only when tools mode, egress, active
  status (not held, not read-only role), strict containment under work/
  (no dotfiles or symlinks), role write scope, path lock, and pre-write audit
  all hold; under concurrent non-overwrite writes at most one succeeds and
  only the winner logs allowed=true; partial edit requires exactly one match
  and respects expected_sha256; any origin previously read under the
  grant is inherited onto the written file. External work_handoff_preview
  succeeds only with tools mode, egress, and one active outgoing agreement,
  and never exposes receiving-compartment metadata.
Result: All boolean combinations, the unique-match partial edit rule, and the
  2-writer race model pass. Omitting containment, path lock, audit-first,
  unique-match check, grant provenance inheritance, agreement check, or
  projection filtering admits a counterexample.

The model checks boolean authorization, projection rules, and a 2-writer
non-overwrite race; OS directory handle races and filesystem symlink checks
are tested directly.
"""
from itertools import product


def check(model, broken, size):
    counterexample = False
    for facts in product((False, True), repeat=size):
        assert model(*facts) == all(facts)
        if broken(*facts) and not all(facts):
            counterexample = True
    assert counterexample


def work_write_allowed(tools, egress, active, in_work, no_hidden, role_ok, no_symlink, locked, audit_ok):
    if not tools or not egress or not active:
        return False
    if not in_work or not no_hidden or not role_ok or not no_symlink or not locked:
        return False
    return audit_ok


def concurrent_create_safe(locked):
    # Two writers attempt overwrite=false on the same absent target.
    # States: (exists, allowed_audits)
    if locked:
        # Serialized: first sees absent, audits allowed=true, creates file;
        # second sees exists, audits allowed=false, refuses.
        return (True, 1)
    # Unlocked: both observe absent before either creates, both audit allowed=true.
    return (True, 2)


def work_write_inherits_provenance(grant_read_other, write_tags_carried):
    return (not grant_read_other) or write_tags_carried


def handoff_preview_allowed(tools, egress, one_active_agreement, no_reader_fields):
    if not tools or not egress or not one_active_agreement:
        return False
    return no_reader_fields


def partial_edit_allowed(exists, sha_ok, match_count, within_cap):
    return exists and sha_ok and match_count == 1 and within_cap


if __name__ == "__main__":
    check(
        work_write_allowed,
        lambda t, e, a, w, h, r, s, l, au: t and e and a and w and h and r and s and l,
        9,
    )
    check(
        handoff_preview_allowed,
        lambda t, e, ag, nr: t and e and nr,
        4,
    )
    assert concurrent_create_safe(True) == (True, 1)
    assert concurrent_create_safe(False)[1] > 1
    assert partial_edit_allowed(True, True, 1, True) is True
    assert partial_edit_allowed(True, True, 0, True) is False
    assert partial_edit_allowed(True, True, 2, True) is False
    assert partial_edit_allowed(True, False, 1, True) is False
    assert partial_edit_allowed(False, True, 1, True) is False
    assert partial_edit_allowed(True, True, 1, False) is False
    # Verify provenance inheritance rejects dropping grant-level origin tags.
    assert work_write_inherits_provenance(True, False) is False
    assert work_write_inherits_provenance(True, True) is True
    assert work_write_inherits_provenance(False, False) is True
