# cpt-gui

Out-of-core MCP stdio proxy wrapping MIT [`cua-driver`](https://github.com/trycua/cua) (`cua-driver mcp --pid <PID>`) so CPT compartments can govern GUI automation without putting any GUI or OS-specific code in CPT core (`src/`).

## Build

```sh
cargo build --release -p cpt-gui
```

## Install `cua-driver`

```sh
cpt tools plan cua_driver      # what it would do
cpt tools install cua_driver   # the release archive, checked by its sha256, into cpt's own folder (macOS, Linux)
cpt tools pin cua_driver       # from now on a changed one is not run
```

Do not use the project's own install script with cpt: it also connects `cua-driver` straight to Claude Code, Codex and Cursor, past cpt's approvals and this proxy's limits. On Windows, download the release's zip and put `cua-driver.exe` on `PATH`, or name it with `--driver`.

On macOS it needs Accessibility and Screen Recording. With `--pid`, `cua-driver` works in the process `cpt-gui` starts instead of through the running `CuaDriver.app`, so macOS may ask on behalf of the app that started it all (the terminal or AI client). Look at the name in the request: what is allowed for that app holds for everything it starts. Until Screen Recording is allowed, `computer` answers `missing driver data`, and the reason is on standard error.

## Usage

```sh
cpt-gui --pid <PID> [--cpt <abs-path> | --driver <abs-path>] [--read-only] [--text-only] [--max-actions N] [--count-file <abs-path>] [--allow-foreground]
```

| Flag | Purpose |
|---|---|
| `--pid <PID>` | Required. Locks `cua-driver mcp --pid <PID>` to one exact target process. |
| `--cpt <abs-path>` | The `cpt` program. Runs the `cua-driver` that `cpt tools` lists, and refuses one that is missing or changed since it was pinned. |
| `--driver <abs-path>` | Names `cua-driver` itself instead. Without either it is looked up on `PATH`. |
| `--read-only` | Allows only calls known to observe (a list of `cua-driver` tools, and `computer` without actions). Everything else is refused, tools cpt-gui does not know included. |
| `--text-only` | Forwards `--text-only` to `cua-driver` to omit screenshots. |
| `--max-actions <N>` | Caps the actions forwarded (default `50`). A call that is not known to observe counts as one, or as many as its `actions` / `steps`. `run_script` is refused: its actions cannot be counted. |
| `--count-file <abs-path>` | Keeps the count in this file, for every `cpt-gui` that names it and the same PID. Without it each process counts from 0. |
| `--allow-foreground` | Permits requests that bring the app forward: `focus`, `foreground`, `foreground_fallback`, `delivery_mode: "foreground"`, `bring_to_front` (refused by default). |

A request needs an `id`; one without is refused and does not reach the driver.

If `cua-driver` is lost during a call, `cpt-gui` never restarts it or replays the call. After an observation it answers with JSON-RPC error `-32002`. After a call that may have changed the app it gives no answer and exits with an error, so that CPT records the outcome as unknown and waits for someone to look, instead of a failure that would be asked for again.

## CPT Connector Recipe

Register in `<config>/connections.toml`:

```toml
[gui-app]
kind = "connector"
command = "/absolute/path/to/cpt-gui"
args = ["--cpt", "/absolute/path/to/cpt", "--pid", "12345", "--read-only", "--max-actions", "20"]
```

CPT passes a connector none of its own variables: with a `CPT_STATE_DIR` or `CPT_CONFIG_DIR` other than the default, set them in the connection's `env` too.

`cpt-gui` tells `cua-driver` to send no usage data and to check for no updates.

Allow it only in the compartment that needs it (`.label.toml`):

```toml
allow = ["gui-app"]
```

For destructive or mutating GUI operations, declare them in CPT's normal connector / `act` approval flow so a human or live `autonomy.toml` rule approves before `cpt-gui` runs without `--read-only`.

CPT starts the connector anew for each approved write. Give such a connection `--count-file` (an absolute path in a folder that agents cannot write to), or `--max-actions` limits each approval instead of all of them together. Delete the file to start the count again.
