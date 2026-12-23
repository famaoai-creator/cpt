# cpt-gui

Out-of-core MCP stdio proxy wrapping MIT [`cua-driver`](https://github.com/trycua/cua) (`cua-driver mcp --pid <PID>`) so CPT compartments can govern GUI automation without putting any GUI or OS-specific code in CPT core (`src/`).

## Build

```sh
cargo build --release -p cpt-gui
```

## Usage

```sh
cpt-gui --pid <PID> [--driver <abs-path>] [--read-only] [--text-only] [--max-actions N] [--allow-foreground]
```

| Flag | Purpose |
|---|---|
| `--pid <PID>` | Required. Locks `cua-driver mcp --pid <PID>` to one exact target process. |
| `--driver <abs-path>` | Optional explicit absolute path to `cua-driver` (otherwise resolved via `PATH`). |
| `--read-only` | Allows observation calls and refuses non-empty `actions` or `steps` arrays. |
| `--text-only` | Forwards `--text-only` to `cua-driver` to omit screenshots. |
| `--max-actions <N>` | Caps total mutating actions forwarded per session (default `50`). |
| `--allow-foreground` | Permits `focus: true` / `foreground: true` requests (refused by default). |

If `cua-driver` disconnects mid-call, `cpt-gui` never restarts or replays the call: it returns JSON-RPC error `-32002` instructing the caller to re-observe state first, then exits cleanly.

## CPT Connector Recipe

Register in `<config>/connections.toml`:

```toml
[gui-app]
kind = "connector"
command = "/absolute/path/to/cpt-gui"
args = ["--pid", "12345", "--read-only", "--max-actions", "20"]
```

Allow it only in the compartment that needs it (`.label.toml`):

```toml
allow = ["gui-app"]
```

For destructive or mutating GUI operations, declare them in CPT's normal connector / `act` approval flow so a human or live `autonomy.toml` rule approves before `cpt-gui` runs without `--read-only`.
