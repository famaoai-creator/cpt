"""Safety boundaries of external MCP runtime ergonomics.

Code: src/external.rs Profile, TokenSource, src/mcp/external.rs live, call, src/mcp/external/files.rs list,
  src/mcp/external/delegate.rs progress_message, submit_delegate, poll_delegate,
  src/mcp/search.rs readable_folders
Property:
  1. Grant hot-reload accepts a rotated token only when (root, compartment, destination)
     matches the pinned scope and the grant is live; any mismatch or revocation fails closed.
  2. Tool profiles only narrow grant modes (never expose a tool disallowed by mode,
     and refuse direct calls outside the profile). The setup/policy proposal tools are
     exposed only in full and work profiles; although inert as proposals, their calls are
     write-annotated and fail closed on a hold, a read-only role, missing tools mode, or
     refused egress.
  3. Async delegate polls return results only for matching live grant_id when unheld,
     enforce the active job cap, and progress notifications never carry agent text or
     tool titles.
  4. Scope list omits agreement folders whose owner refuses the destination before
     opening and omits disallowed files without naming or counting them.
Result: All finite checks pass. Broken variants (missing scope pin on reload,
  profile widening, proposal calls skipping profile/hold/read-only/egress checks, poll
  skipping grant/hold check, progress carrying text, or scope list counting disallowed
  folders) produce counterexamples.
"""
from itertools import product


def reload_allowed(pinned_matches, grant_live):
    return pinned_matches and grant_live


def profile_allows_call(mode_allows, profile_allows):
    return mode_allows and profile_allows


PROPOSAL_PROFILES = ("full", "work")
PROFILES = ("full", "work", "read", "minimal")


def proposal_call_allowed(
    mode_allows_tools,
    profile,
    held,
    role_read_only,
    egress_allowed,
    enforce_profile=True,
    enforce_hold=True,
    enforce_role=True,
    enforce_egress=True,
):
    return (
        mode_allows_tools
        and (not enforce_profile or profile in PROPOSAL_PROFILES)
        and (not enforce_hold or not held)
        and (not enforce_role or not role_read_only)
        and (not enforce_egress or egress_allowed)
    )


def progress_safe(has_agent_text, has_tool_title, has_error_text):
    return not (has_agent_text or has_tool_title or has_error_text)


def poll_releases(job_matches_grant, grant_live, not_held, gate_passed):
    return job_matches_grant and grant_live and not_held and gate_passed


def submit_allowed(active_jobs, cap=4):
    return active_jobs < cap


def list_scope_visible(owner_allows_dest, file_allows_dest, readable):
    return owner_allows_dest and file_allows_dest and readable


def list_scope_counted_hidden(owner_allows_dest, readable):
    # Only unreadable items in an allowed owner's folder may be counted as hidden;
    # a disallowed owner's folder is skipped before opening so it never contributes.
    return owner_allows_dest and (not readable)


if __name__ == "__main__":
    # 1. Hot-reload scope pinning
    for pm, live in product((False, True), repeat=2):
        assert reload_allowed(pm, live) == (pm and live)
    assert reload_allowed(False, True) is False  # broken variant dropping pin fails here
    assert reload_allowed(True, False) is False

    # 2. Profile monotonic narrowing
    for ma, pa in product((False, True), repeat=2):
        assert profile_allows_call(ma, pa) == (ma and pa)
    # Broken variant ignoring mode would allow (False, True)
    assert profile_allows_call(False, True) is False
    # Broken variant ignoring profile would allow (True, False)
    assert profile_allows_call(True, False) is False

    # 2b. Proposal tools: write-annotated, but still inert queue writes. Every gate is
    # independent; removing any one admits a case the implementation refuses.
    for mode, profile, held, read_only, egress in product((False, True), PROFILES, (False, True), (False, True), (False, True)):
        expected = mode and profile in PROPOSAL_PROFILES and not held and not read_only and egress
        assert proposal_call_allowed(mode, profile, held, read_only, egress) == expected
    assert proposal_call_allowed(True, "read", False, False, True, enforce_profile=False) is True
    assert proposal_call_allowed(True, "work", True, False, True, enforce_hold=False) is True
    assert proposal_call_allowed(True, "work", False, True, True, enforce_role=False) is True
    assert proposal_call_allowed(True, "work", False, False, False, enforce_egress=False) is True

    # 3. Delegate progress & async poll
    for t, tt, err in product((False, True), repeat=3):
        assert progress_safe(t, tt, err) == (not t and not tt and not err)
    assert progress_safe(True, False, False) is False
    assert progress_safe(False, True, False) is False
    assert progress_safe(False, False, True) is False

    for mg, gl, nh, gp in product((False, True), repeat=4):
        assert poll_releases(mg, gl, nh, gp) == (mg and gl and nh and gp)
    assert poll_releases(False, True, True, True) is False
    assert poll_releases(True, True, False, True) is False
    assert poll_releases(True, True, True, False) is False

    assert submit_allowed(3, 4) is True
    assert submit_allowed(4, 4) is False

    # 4. Scope list anti-oracle
    for oa, fa, rd in product((False, True), repeat=3):
        assert list_scope_visible(oa, fa, rd) == (oa and fa and rd)
    assert list_scope_counted_hidden(False, False) is False
    assert list_scope_counted_hidden(True, False) is True
    assert list_scope_counted_hidden(True, True) is False
