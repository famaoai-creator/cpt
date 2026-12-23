# External MCP client onboarding, skill delivery, and strict framing

## Prior behavior

- `cpt mcp grant` printed a `mcp_config` JSON snippet for the human to copy manually into each external client's config file and skill folder.
- `cpt mcp --external` advertised only `capabilities.tools`, had no tool safety annotations, parsed stdio lines with plain `serde_json::from_str` (allowing duplicate keys, batch arrays, and float IDs), and did not serve `.agents/skills/cpt/SKILL.md` over MCP.
- `cpt_adapter::mcp_configs::known()` did not include Antigravity's `~/.gemini/config/mcp_config.json`.

## New behavior

1. **Declarative external client registry (`crates/cpt-adapter/src/external_clients.rs`)**
   - Keeps all vendor-specific paths, environment overrides, config formats (JSON/TOML), MCP entry shapes, and skill locations outside `src/`.
   - Embeds `.agents/skills/cpt/SKILL.md` as the single source of truth (`SKILL_URI = "skill://cpt/SKILL.md"`).
   - Adds Antigravity's `~/.gemini/config/mcp_config.json` to `cpt_adapter::mcp_configs::known()`.

2. **Safe onboarding commands (`src/external_setup.rs`, `src/external.rs`, `src/main.rs`)**
   - `cpt mcp clients [--installed] [--server-name <name>]` (`cpt.mcp-clients/1`): detects installed clients, checks whether the MCP entry exists without printing secret values, reports `mcp_auth_mode` (`grant_file` | `inline_token` | `other`), and reports skill status (`up_to_date`, `outdated`, `modified_by_user`, `covered_by_shared`, `symlink_refused`, `missing`, `unsupported`).
   - `cpt mcp grant ... [--client <id>] [--server-name <name>] [--inline-token] [--install-skill] [--force] [--dry-run]`: validates grant parameters (`validate_grant`), client configs, and skill targets before issuing a grant; defaults to secret-free client configs backed by a private (`0600`) `<state>/external-grants/<id>.token` file referenced via `CPT_EXTERNAL_GRANT_FILE` (auto-deleted on `revoke` or expiry; `--inline-token` opts into inline `CPT_EXTERNAL_GRANT`); atomically writes MCP configs with `0600` permissions, preserves unrelated JSON keys and TOML comments (`toml_edit`), and, on any failure after the grant, revokes it and puts the client's config back. The token is not printed once it is stored for the client.
   - Renewing a client replaces only what cpt wrote in its entry (other settings stay) and revokes the grant it replaces (`replaced_grant`). An entry cpt did not write, or one whose live grant serves another compartment, is refused: use `--server-name`.
   - Client configs are edited under a cpt lock and only over the text that was read. A config that is a link stays a link (its target is edited; `--inline-token` is refused through a link). Parse errors give the line and column, never the text. A config with comments or trailing commas (often Zed's and VS Code's) is not edited; the error says how to add the entry by hand.
   - `cpt mcp install-skill <client|--all> [--force] [--dry-run]` (`cpt.mcp-skill/1`): deduplicates shared skill directories (`also_reads`) accurately in both live and `--dry-run` batch runs, rejects symlinks, audits `external-skill-install` inside a managed tree, and refuses to overwrite user-edited copies unless `--force` is passed. A copy an earlier cpt wrote (its hash is kept in `<state>/external-skills.json`) is updated without `--force`. A client that fails is reported as `failed` with its `error`, and the others go on; the command then exits with an error.
   - `cpt mcp uninstall <client> [--server-name <name>] [--remove-skill] [--force]` (`cpt.mcp-uninstall/1`): removes only the named MCP entry, revokes the grant it used (`revoked_grant`), keeps a skill that another installed client reads (`shared`, `used_by`) and respects symlink and user-edit protection on `--remove-skill`.
   - `people_only()` now explicitly blocks processes carrying `CPT_EXTERNAL_GRANT` or `CPT_EXTERNAL_GRANT_FILE`, even if a PTY or `CPT_CONSOLE_GRANT` is present.

3. **MCP skill delivery, modern `2026-07-28` discovery, strict JSON-RPC framing, and tool annotations (`src/mcp/external.rs`, `crates/cpt-adapter/src/mcp.rs`)**
   - Supports legacy MCP `2025-06-18` (`initialize` advertising `resources` and `experimental["io.modelcontextprotocol/skills"]`) AND modern MCP `2026-07-28` (`server/discover` and per-request `_meta["io.modelcontextprotocol/protocolVersion"]`, adding `resultType: "complete"`, `ttlMs: 0`, and `cacheScope: "private"`). `server/discover` gives `supportedVersions`; an unsupported per-request version is answered with `-32022` and the versions served; results carry the server's name and version in `_meta`.
   - `resources/list`, `resources/read`, `skills/list`, and `skills/get` serve the bundled skill at `skill://cpt/SKILL.md` with its `sha256:` digest (skill entries have `frontmatter` and `resources[].digest`, as the skills extension defines) (never reading arbitrary paths from disk; rejects unknown URIs with `-32602`; fails closed on revoked grants).
   - `scope_status` includes `skill_uri` and `skill_sha256`.
   - `tools/list` attaches MCP `annotations` (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) distinguishing read-only, local ledger/work writes, and external/delegated actions.
   - `ExternalServer::serve()` parses incoming stdio lines with `cpt_adapter::mcp::message()`, rejecting JSON-RPC batches, non-objects, duplicate keys, and non-i64 numeric IDs.

## Migration / compatibility

- Existing `cpt mcp grant` invocations without `--client` behave identically, with optional fields (`dry_run`, `token_storage`, `grant_file`, `client`, `server_name`, `installed_config`, `installed_skill`) added to `cpt.mcp-grant/1`.
- Passing `--client` now writes `CPT_EXTERNAL_GRANT_FILE` (secret-free client config) by default; pass `--inline-token` to restore inline `CPT_EXTERNAL_GRANT`.
- No existing schemas or flags were removed or changed incompatibly.
