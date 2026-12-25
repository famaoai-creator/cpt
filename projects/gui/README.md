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

On macOS it needs Accessibility and Screen Recording. With `--pid`, `cua-driver` works in the process `cpt-gui` starts instead of through the running `CuaDriver.app`, so macOS holds the app that started it all responsible: started from Terminal, it used Terminal's permissions. What is allowed for that app holds for everything it starts.

## Usage

```sh
cpt-gui --pid <PID> [--cpt <abs-path> | --driver <abs-path>] [--read-only] [--max-actions N] [--count-file <abs-path>] [--allow-foreground] [--allow-capture-prompt]
```

| Flag | Purpose |
|---|---|
| `--pid <PID>` | Required. Locks `cua-driver mcp --pid <PID>` to one exact target process. |
| `--cpt <abs-path>` | The `cpt` program. Runs the `cua-driver` that `cpt tools` lists, and refuses one that is missing or changed since it was pinned. |
| `--driver <abs-path>` | Names `cua-driver` itself instead. Without either it is looked up on `PATH`. |
| `--read-only` | Allows only calls known to observe (a list of `cua-driver` tools, and `computer` without actions). Everything else is refused, tools cpt-gui does not know included. |
| `--max-actions <N>` | Caps the actions forwarded (default `50`). A call that is not known to observe counts as one, or as many as its `actions` / `steps`. `run_script` is refused: its actions cannot be counted. |
| `--count-file <abs-path>` | Keeps the count in this file, for every `cpt-gui` that names it and the same PID. Without it each process counts from 0. |
| `--allow-foreground` | Permits requests that bring the app forward: `focus`, `foreground`, `foreground_fallback`, `delivery_mode: "foreground"`, `bring_to_front` (refused by default). It is passed on as `--foreground`, with which `cua-driver` may also move the real pointer and show what lies over the window. |
| `--allow-capture-prompt` | macOS: lets `cua-driver` capture even if the system may then ask the person, over what they are doing. Needed there for `computer` to work at all: without it `cua-driver` does not capture with `--pid`, even where that is allowed already. |

A request needs an `id`; one without is refused and does not reach the driver.

If `cua-driver` is lost during a call, `cpt-gui` never restarts it or replays the call. After an observation it answers with JSON-RPC error `-32002`. After a call that may have changed the app it gives no answer and exits with an error, so that CPT records the outcome as unknown and waits for someone to look, instead of a failure that would be asked for again.

## CPT Connector Recipe

Register in `<config>/connections.toml`:

```toml
[gui-app]
kind = "connector"
command = "/absolute/path/to/cpt-gui"
args = ["--cpt", "/absolute/path/to/cpt", "--pid", "12345", "--allow-capture-prompt", "--read-only", "--max-actions", "20"]
```

CPT passes a connector none of its own variables: with a `CPT_STATE_DIR` or `CPT_CONFIG_DIR` other than the default, set them in the connection's `env` too.

`cpt-gui` tells `cua-driver` to send no usage data and to check for no updates.

Allow it only in the compartment that needs it (`.label.toml`):

```toml
allow = ["gui-app"]
```

For destructive or mutating GUI operations, declare them in CPT's normal connector / `act` approval flow so a human or live `autonomy.toml` rule approves before `cpt-gui` runs without `--read-only`.

For [external connector sessions](../../docs/changes/external-connector-sessions.md), opt in with `external_session = true` and declare only observation tools such as `get_window_state` in `reads`. Keep the mixed `computer` tool in `effects` on a write-enabled connection. Give it the effect of the most consequential action it can perform. Keep the PID restriction. Start with `connector_read`, then pass the session to `act_request`. A session write requires immediate approval.

Outside a retained session, CPT starts the connector anew for each approved write. Give such a connection `--count-file` (an absolute path in a folder that agents cannot write to), or `--max-actions` limits each process separately. Delete the file to start the count again.
