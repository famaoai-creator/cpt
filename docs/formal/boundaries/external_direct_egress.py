"""Central baseline egress for external MCP direct tools.

Code: src/mcp/external.rs `call` (the direct-tool dispatch), `require_egress`;
  src/mcp/external/connectors.rs `connector`; src/mcp/external/delegate.rs
  `finish_delegate`; the tool handlers that still check file, ledger and work origins
Property: D1 a direct tool's handler runs only when the compartment label allows the
  grant's destination for an empty origin set (a sessionful connector operation is direct
  because it uses references disclosed directly); D2 a direct answer leaves only when its
  dynamic origins also allow that destination; D3 `scope_status` remains available when
  direct egress is refused, because it is how the client learns why; D4 `delegate` may run
  when direct egress is refused, but its answer is independently gated by origins and the
  send filter; D5 a refused direct write has no handler side effect; D6 a stateless
  connector write may dispatch without that baseline, because it has a post-dispatch
  disclosure gate, but its protected answer leaves only when destination and filter pass
Result: holds exhaustively for the direct shapes and the exceptions (48 cases). Broken
  variants that omit the central check, miss direct writes, check no dynamic origin, close
  the documented exceptions, or disclose a stateless connector answer each have a
  counterexample.

The model assumes the unrelated gates (live grant, mode, profile, phase, hold and role)
pass; they are modeled in external_mcp_runtime_ergonomics.py and external_waiting.py.
`direct_read` and `direct_write` stand for the ordinary tools in the central direct-tool
branch. `connector_session` stands for `connector_read`, `connector_close` and sessionful
`act_request`. The integration test iterates the actual tool list so a newly added tool
cannot be missed silently; the connector lease and unknown-outcome properties are modeled
in external_connector_session.py.
"""

TOOLS = ("scope_status", "delegate", "direct_read", "direct_write", "connector_stateless", "connector_session")
DIRECT = ("direct_read", "direct_write", "connector_session")


def direct_write(tool):
    return tool in ("direct_write", "connector_session")


def run_tool(tool, baseline, origin, filter_ok, variant="new"):
    """(handler ran, protected answer leaves, local side effect) with other gates passing."""
    if tool == "scope_status":
        if variant == "close-scope" and not baseline:
            return False, False, False
        return True, True, False
    if tool == "delegate":
        if variant == "close-delegate" and not baseline:
            return False, False, False
        return True, origin and filter_ok, False
    if tool == "connector_stateless":
        if variant == "close-stateless" and not baseline:
            return False, False, False
        disclosed = (baseline and filter_ok) or variant == "stateless-discloses"
        return True, disclosed, True

    central_allows = baseline or variant == "no-central" or (variant == "write-missed" and direct_write(tool))
    if not central_allows:
        return False, False, False
    dynamic_allows = origin or variant == "no-origin"
    return True, dynamic_allows, direct_write(tool)


def violation(tool, baseline, origin, filter_ok, result):
    ran, out, side_effect = result
    direct = tool in DIRECT
    if direct_write(tool) and not baseline and side_effect:
        return "D5"
    if direct and not baseline and ran:
        return "D1"
    if direct and out and not (baseline and origin):
        return "D2"
    if tool == "scope_status" and not out:
        return "D3"
    if tool == "delegate" and (not ran or out != (origin and filter_ok)):
        return "D4"
    if tool == "connector_stateless" and (not ran or out != (baseline and filter_ok)):
        return "D6"
    return None


def check(variant="new"):
    n = 0
    for tool in TOOLS:
        for baseline in (False, True):
            for origin in (False, True):
                for filter_ok in (False, True):
                    n += 1
                    result = run_tool(tool, baseline, origin, filter_ok, variant)
                    bad = violation(tool, baseline, origin, filter_ok, result)
                    if bad:
                        return (bad, (tool, baseline, origin, filter_ok)), n
    return None, n


def main():
    bad, n = check()
    if bad:
        print(f"the central check breaks {bad[0]} in {bad[1]}")
        return 1
    print(f"new: D1-D6 hold in {n} cases")
    expected = {
        "no-central": "D1",
        "write-missed": "D5",
        "no-origin": "D2",
        "close-scope": "D3",
        "close-delegate": "D4",
        "close-stateless": "D6",
        "stateless-discloses": "D6",
    }
    for variant, want in expected.items():
        bad, _ = check(variant)
        got = bad[0] if bad else None
        if got != want:
            print(f"faulty variant {variant}: no {want} counterexample (got {bad})")
            return 1
        print(f"faulty variant {variant}: counterexample to {got} in {bad[1]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
