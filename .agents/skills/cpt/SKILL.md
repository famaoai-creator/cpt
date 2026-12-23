---
name: cpt
description: >-
  Operate CPT compartments safely from an external AI agent using the scoped
  MCP bridge (`cpt mcp --external`). Use when reading/searching compartment
  files, managing work items/decisions/agenda, drafting channel envelopes,
  delegating confidential tasks into `cpt run`, or guiding a human through
  CPT setup and approvals.
---

# Using CPT from an External Agent (External Scope First)

Use **`cpt mcp --external`** (backed by a person-issued `CPT_EXTERNAL_GRANT`) as the primary interface for interacting with a CPT compartment. Reserve bare `cpt` CLI calls for read-only diagnostics (`cpt caller`, `cpt guide`, `cpt check`, `cpt do --json`, `cpt mcp grants`) and for handing exact `people_only` commands to the human.

## 1. Check Your Context First

- **Inside `cpt run` (`CPT_SESSION` set):** Use the internal `cpt` MCP server and compartment file tools. Never run `cpt mcp --external` or `people_only` commands.
- **Outside `cpt run` with `cpt` MCP connected:** Start by calling **`scope_status`**. Read:
  - `compartment`, `destination`, `role`, `mode` (`tools` | `delegate` | `both`)
  - `phase` (`open` | `grace` | ended), `held`, `read_only_role`, `expires_in_seconds`
  - `direct_egress_allowed`, `direct_egress_reason`
  - `delegate_allowed`, `delegate_llms`, `channels`
- **Outside `cpt run` without `cpt` MCP connected:** Go to [First-Time Connection](#first-time-connection-human-handoff).

## 2. Choose Bridge 2 (Direct Tools) vs. Bridge 1 (`delegate` / `do_plan`)

| Situation | Action |
|---|---|
| `direct_egress_allowed: true` and `mode` allows `tools` | Use **Bridge 2** tools directly: `read`, `listen`, `list`, `search`, `inspect`, `definitions`, `knowledge_health`, `agenda`, `decisions`, `raise_issue`, `propose_decision`, `work_list`, `work_show`, `work_open`, `work_evidence`, `work_deliver`, `act_request`, and `send` (draft envelope only — never sends immediately). |
| `direct_egress_allowed: false`, or a specific file/folder is refused by provenance (e.g., an agreed share from a compartment that disallows `destination`) | Use **Bridge 1** (`delegate`) when `delegate_allowed: true`: the task executes inside `cpt run` with hooks and provenance tracking, and `CPT_EXTERNAL_GRANT` is stripped from the inner agent. |
| Preparing a workflow before execution | Call **`do_plan`** (read-only, locked to the grant's compartment). Return `stage`, `will`, `notes`, and `plan_sha256` to the human for approval. |
| `delegate` returns `answer_withheld: true` | Do not retry to extract the text. Report `withheld_reason`, `run`, `filter_verdict`, and `facts` so the human can inspect via `cpt filter list` or `cpt work show`. |
| `held` is non-null or `phase` is `grace` / closed | Stop mutating work and inform the human (`scope_status` still reports status during `grace`). |

**Never bypass CPT refusals** by reading compartment directories directly from disk or shell.

## 3. First-Time Connection (Human Handoff)

Issuing and revoking external grants are **`people_only`** operations. Ask the human to run the grant command in a terminal inside their managed tree (the folder containing `.cpt-root.toml`):

```sh
cpt mcp grant <compartment> --destination agy --mode both --hours 12
```

Then ask them to:
1. Copy the printed `mcp_config` block into `~/.gemini/config/mcp_config.json` under `mcpServers.cpt` (it already forwards `CPT_CONFIG_DIR` and `CPT_STATE_DIR` when explicitly set).
2. Optionally copy this skill to `~/.gemini/config/skills/cpt/SKILL.md` so it is available in workspaces outside the `cpt` repo.
3. Keep the managed tree outside any untrusted external agent workspace so confidential files cannot be read directly off disk.

To revoke immediately:

```sh
cpt mcp revoke <grant-id>
cpt mcp revoke --compartment <compartment>
cpt mcp revoke --all
```

## 4. Hard Boundaries (`people_only`)

`CPT_EXTERNAL_GRANT` **never** grants person authority, and the external MCP bridge never exposes `shell`, `terminal_*`, `talk_*`, hosted connectors, `propose_label_change`, or `propose_extension_grant`.

Never retry `kind: "people_only"` errors. Hand these commands directly to the human's terminal:
- `cpt mcp grant`, `cpt mcp revoke`
- `cpt ext accept`, `cpt autonomy init`, `cpt label set`
- `cpt work review` (without `--auto`), `cpt decisions decide`
- `cpt filter pass`, `cpt do --apply <plan_sha256>`

## 5. References

- Overview & CLI contract: [README.md](../../../README.md)
- External MCP bridge details: [external-client-mcp-bridge.md](../../../docs/changes/external-client-mcp-bridge.md)
- Task recipes & error kinds: [docs/recipes.md](../../../docs/recipes.md) · [docs/operations.md](../../../docs/operations.md)
- Full documentation hub: [docs/README.md](../../../docs/README.md)
