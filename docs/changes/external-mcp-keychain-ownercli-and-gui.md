# OS keychain token storage, OwnerCli delegation, and out-of-core GUI connector

## Prior behavior

- `cpt mcp grant --client <id>` supported `CPT_EXTERNAL_GRANT_FILE` (`0600` token file) and opt-in `--inline-token`, but had no OS credential-store backend and always edited client config files directly.
- No out-of-core wrapper existed for connecting MIT `cua-driver` (`cua-driver mcp --pid <PID>`) as a CPT connector.

## New behavior

1. **OS keychain token storage (`src/external.rs`, `src/main.rs`)**
   - Added `--token-storage grant-file|keychain|inline` on `cpt mcp grant` (`--inline-token` remains an alias for `inline`).
   - `keychain` stores the grant token in the OS credential store under `cpt:external-grants` (hashed per non-default state dir; file backend `0600` when `CPT_SECRET_BACKEND=file`) and writes only `CPT_EXTERNAL_GRANT_KEYRING=<grant-id>` into the client config.
   - `revoke`, `revoke_matching`, and expired grant cleanup remove the keychain entry alongside `.json` and `.token`.
   - `cpt mcp clients` reports `mcp_auth_mode: "keychain"` when `CPT_EXTERNAL_GRANT_KEYRING` is configured.

2. **`OwnerCli` delegation (`crates/cpt-adapter/src/external_clients.rs`, `src/external_setup.rs`, `src/main.rs`)**
   - Added `OwnerCli` (`claude mcp add-json` / `claude mcp remove`) to `McpTarget` for `claude-code`.
   - Used automatically when the CLI binary is resolved on `PATH` and `token_storage != inline` (plaintext secrets are never passed on child argv). Fails closed if the CLI returns a non-zero exit status or times out.
   - Reports `install_method` (`"owner_cli"` | `"direct_file"`) in `cpt.mcp-grant/1` and `cpt.mcp-uninstall/1` outputs and audit entries.

3. **Out-of-core `cua-driver` connector (`projects/gui`, crate `cpt-gui`)**
   - Standalone MIT proxy crate depending only on `cpt-client` and `serde_json` (zero changes to CPT core for GUI handling).
   - Locks `cua-driver mcp --pid <PID>` to one target PID, enforces `--read-only`, `--allow-foreground` (default off), and `--max-actions` (default `50`), rejects JSON-RPC batches, and returns `-32002` without replaying if `cua-driver` disconnects mid-call.

## Migration / compatibility

- Existing `cpt mcp grant` flags continue to work unchanged.
- `cpt.mcp-grant/1` adds `"keychain"` to the `token_storage` enum and adds optional `install_method`; `cpt.mcp-uninstall/1` adds optional `install_method`.
