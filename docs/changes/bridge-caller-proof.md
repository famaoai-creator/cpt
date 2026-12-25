# The connector bridge fills secrets only for what cpt started; `cpt __with-secrets` is retired

## Before

`cpt __mcp-bridge <compartment>` and `cpt __with-secrets <compartment> -- <program>` read
the compartment's secrets from the OS's store for any caller whose `CPT_SESSION` named
the compartment. A bridge started without `CPT_RUN` and `CPT_ROOT` passed every call
through with no gate and no record. The only defence was the session's box (it closes the
keychain files and cpt's config folder); where the box does not close the store to `cpt`,
an agent's shell could start either command itself and have any compartment's secrets
filled into a program of its choosing.

## Now

The bridge shows who started it before it opens the store
([connections](../reference/connections.md)):

- **A session's connector**: the launch it names (`CPT_RUN`, `CPT_ROOT`) is in the tree's
  audit log, has not ended, was started for this compartment, and the bridge holds its key
  (`CPT_RUN_KEY`). The connector's program, arguments, environment and URL must be what
  `cpt run` recorded for that launch (`connectors_sha256` in the launch's start event): a
  launch holds its own key, so the key alone would let its agent wrap any program.
- **cpt's own call** (`cpt act`, `cpt act read`, a write a person or a rule decided):
  `cpt act` records the call in the audit log (`access: "own-call"`, with the SHA-256 of a
  key) and gives the key to the bridge it starts. Only such a bridge runs without a
  launch's gate.
- Anything else is refused before a secret is read, and the error says how a bridge is
  started.

`cpt __with-secrets` fills nothing any more and exits with an error. cpt has started every
connector behind the bridge for some time; the command had no caller left in cpt, took the
caller's word for its compartment, and what could still show a launch's key to it is the
launch's own agent.

## What stops working, and what to do

- **An MCP configuration written by hand, or copied from an earlier session, that starts
  `cpt __mcp-bridge` or `cpt __with-secrets`.** The error is `a connector's bridge is
  started by cpt only …` or `cpt __with-secrets no longer starts anything …`. Put the
  connector in `connections.toml` (`env = { NAME = "{secret:<name>}" }`, or `url` and
  `headers`), allow it in the compartment's label, and start the session with `cpt run`:
  it writes the configuration, with the launch's key, each time.
- **A session started by a cpt older than this change, still running after the update.**
  Its connectors keep running. One that the agent restarts is checked by the new cpt: it
  passes (its launch has a key; a launch recorded before the hashes existed has none to
  compare). A launch recorded before launches had keys is refused: start a new session.
- **Programs that count audit lines.** Each `cpt act` connector call adds one line
  (`tool: "cpt act"`, `access: "own-call"`, `event: "bridge"`); a launch's start event has
  one more field (`connectors_sha256`).

Nothing changes for sessions started with `cpt run`, for `cpt act`, or for connectors in
`connections.toml`.

## Limit

The proof rests on the audit log of the tree `CPT_ROOT` names. A session cannot write its
tree's log. A process outside any box that makes cpt read another tree, with a log it
wrote itself, shows whatever that log says. Binding the tree to the secret store needs a
secret of cpt's own in the store; that is not decided yet
(`docs/formal/sessions/bridge_caller.py` states the assumption).
