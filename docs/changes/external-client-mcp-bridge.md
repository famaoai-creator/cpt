# External client MCP bridge (`cpt mcp --external`)

A person at a terminal can now issue a scoped, revocable external client grant so an agent or tool running outside `cpt run` (such as an IDE agent speaking MCP) can use one compartment through a single MCP server (`cpt mcp --external`) without gaining person authority.

## Commands

- `cpt mcp grant <compartment> --destination <name> [--role <role>] [--mode tools|delegate|both] [--hours N]` (`[person]`, schema `cpt.mcp-grant/1`): creates a grant in `<state>/external-grants/` storing only the SHA-256 hash of the generated secret, rolls back if audit append fails, reports `direct_egress_allowed` (plus a warning `note` when disallowed), and prints a ready-to-use `mcp_config` (forwarding `CPT_CONFIG_DIR`/`CPT_STATE_DIR` when explicitly set).
- `cpt mcp grants` (alias `cpt mcp list`, schema `cpt.mcp-grants/1`): lists active external grants without secrets, with `expires_in_seconds` and `direct_egress_allowed` (expired grants are pruned).
- `cpt mcp revoke <grant> | --compartment <c> | --all` (`[person]`, schema `cpt.mcp-revoke/1`): immediately revokes one grant or all grants matching a compartment (or every grant) and propagates audit errors.
- `cpt mcp --external`: serves stdio JSON-RPC 2.0 MCP using `CPT_EXTERNAL_GRANT`.

## Two bridges under one grant

1. **Bridge 2 — Scoped tools (`tools` / `both`)**: `read`, `listen`, `list`, `search`, `inspect`, `definitions`, `knowledge_health`, `agenda`, `decisions`, `raise_issue`, `propose_decision`, `work_list`, `work_show`, `work_open`, `work_evidence`, `work_deliver`, `act_request`, and `send` (draft envelope only, when the compartment configures channels and the role can write). Every returned payload (including directory listings and `read`/`listen` bounded to 256 KiB) is checked as egress to the grant's `destination` against the compartment label, optional role, and every carried origin owner before leaving `cpt`. `definitions(compartment = "common")` checks egress against the grant's own compartment and role.
2. **Bridge 1 — Confined delegation (`delegate` / `both`)**: `delegate` executes a task inside `cpt run` (where hooks and provenance tracking apply, and `CPT_EXTERNAL_GRANT` is stripped from the inner agent's environment) and withholds the returned answer if it carries origins disallowed for `destination` or is held/refused by `cpt`'s `send` filter.

Always exposed: `scope_status` (also readable in `grace` phase, reporting `phase`, `held`, `read_only_role`, `expires_in_seconds`, `channels`, and delegation LLMs) and read-only `do_plan` (locked to the grant's compartment).

## Boundaries

- `CPT_EXTERNAL_GRANT` never grants person authority (`person()` returns false whenever it is set).
- `cpt mcp --external` refuses to start under an agent session (`CPT_SESSION`, `CPT_RUN`, or an active launch parent).
- Grants are re-verified live on every MCP call, so revocation or expiry takes effect immediately.
- `shell`, `terminal_*`, `talk_*`, hosted connectors, `propose_label_change`, and `propose_extension_grant` are never exposed on the external bridge.
