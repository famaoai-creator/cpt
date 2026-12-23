# Legacy Release & Migration Notes

Historical operational notes, breaking behavior changes, limits, and upgrade guidance moved out of the root `README.md` so the landing page stays focused on getting started. For newer changes, check individual files in `docs/changes/` (see [README.md](README.md)).

## Agent Launch, Hooks & Protocol Limits

- **API connection errors & tool calls** ([agents.md](../reference/agents.md#api)): API failures omit response bodies and print HTTP status plus checks to perform. If output is truncated at the limit or a tool call is malformed, no tool in that response executes. OpenAI-compatible endpoints must return unique call IDs, tool names, and JSON-object arguments.
- **Codex hook verification**: Launching Codex aborts if CPT's hook is missing or its command, key, or hash changed. Verify hook configuration before restarting.
- **Tool/action pattern syntax** ([process.md](../reference/process.md), [autonomy.md](../reference/autonomy.md)): Patterns in `connections.toml` (`reads`, `effects`, `[confirm]`) and `autonomy.toml` (`what`, `tools`) accept only exact names, `*`, `<prefix>*`, or `*<suffix>` (`what` excludes `*<suffix>`). `**`, mid-string `*`, and empty names are rejected on load.
- **Instruction file limits**: On session start, instruction files (`CLAUDE.md`, `.md` files in instruction folders) and their `@` includes must be readable and `<= 1 MiB` or launch is refused. Non-UTF-8 bytes are replaced before checking `@` includes. Non-`.md` files in instruction folders (such as skill images) are skipped if unreadable.
- **`cpt llms` limits** ([network.md](../reference/network.md)): Localhost model listings timing out after 5 s or exceeding `4 MiB` are skipped with a reason (instead of silently truncated). Up to 256 models per server are listed (with the omitted count shown). Profile files over `1 MiB` are not read.
- **MCP bridge (`cpt __mcp-bridge`) validation** ([connections.md](../reference/connections.md)):
  - Lines that are not a single JSON object (JSON-RPC batches, invalid JSON, duplicate keys) are rejected with `id: null` and never forwarded to the connector. Non-object responses from connectors are also blocked.
  - Line limit is `64 MiB`; oversized lines stop the bridge instead of truncating.
  - JSON-RPC error codes follow the spec: `-32700` (parse error) for invalid JSON, `-32600` (invalid request) for batches, non-objects, duplicate keys, or non-integer numeric IDs (`1.5`, `1e2`, `-0`, >64-bit integers). Policy refusals and unanswered connector calls remain `-32000`.
- **Line & input size limits**:
  - `cpt ask` accepts agent output lines up to `64 MiB` (`the agent wrote a line over 64 MiB`). Turns expire on timeout even if the agent stops reading stdin.
  - `cpt mcp`, `cpt talk --stdin`, and `cpt agent` (`acp` and interactive) accept stdin lines up to `64 MiB` (`a line over 64 MiB on standard input`).
  - Operator gate (`gate.toml` `command`) responses over `64 KiB` and `cpt agent` hook responses over `1 MiB` are refused (even with fail-open settings). Timed program executions (filters, judges, devices, workers) exceeding `64 MiB` stdout or keeping stdout open after exit fail instead of returning truncated data.
  - Compartment labels (`.label.toml`) are capped at `1 MiB` across all readers and writers (`cpt label set`, `cpt label check`).
  - JSON stdin requests (`cpt label check|set|propose`, `cpt connections check`, `cpt autonomy propose`) reject inputs over `1 MiB` instead of truncating. (`cpt secret set`: `64 KiB`; `cpt hook`: `1 MiB`; media hooks: `64 KiB`.)
  - `model-prices.json` is capped at `16 MiB`; `cpt config get` rejects files over `1 MiB`; `updates.toml` is capped at `1 MiB` and self-test comparisons at `16 MiB`.
  - Channel backends (`channels.toml` `[backend.<name>]`, bundled `cpt-channel-<kind>`) have a `60 s` per-request timeout and `64 MiB` response cap.
  - `cpt agent` (`agent = "api"`) `key_command` has a `60 s` timeout and `64 KiB` output cap.
- **Proof solver limits (`cpt autonomy verify --prove`)**: When using `z3` (default if `cvc5` is absent, or `CPT_SMT=z3`), total solve time is capped at `120 s` and stdout models at `16 MiB`; stderr is discarded. Split large policies or control packs if proofs exceed `120 s`. `cvc5` retains its `60 s` per-check limit.

## Path Resolution, SHA-256 Pinning & Pricing

- **Absolute program resolution**: Every program CPT spawns is resolved to an absolute path first by a single shared helper. Only absolute directories in `PATH` are searched (Unix requires regular files with execute bit; Windows also checks `.exe`, `.cmd`, `.bat`, `.com`). Relative paths such as `./server` or `bin/gate` are rejected in `gate.toml`, `connections.toml`, MCP servers, `key_command`, `channels.toml`, proof solvers, pinned programs, and agent env vars (`CPT_CLAUDE`, etc.). On Windows, bare `npx` resolves to `npx.cmd`.
- **Extension grant proposals (`<config>/ext/<name>.toml`)** ([extending.md](../extending.md)): Bare command names in program fields (`command`, `program`, `executable`, `keep_awake`, media binary keys) are rejected on `cpt ext propose` with the resolved absolute path shown in the error. Already-accepted grants continue running, with warnings in `cpt ext check`.
- **SHA-256 pins**: All 64-hex SHA-256 pin fields (`tool-runtimes/*.json`, `[put.*]`, `[process.*]`, `connections.toml` `adapter_sha256`/`driver_sha256`, `ext/console.toml`, `cpt ext accept --sha256`, `channels.toml` `[backend.*] sha256`) accept uppercase or lowercase and normalize to lowercase (so Windows `Get-FileHash` output pastes directly). Invalid pins fail immediately on load.
- **Audit log field rename**: New audit rows record agent conversation IDs under `agent_session`. Existing `claude_session` rows remain valid and indexed; consumers reading historical logs should check both.
- **Model pricing & cost** ([agents.md](../reference/agents.md#使った分とコストcpt-cost)): Built-in USD list prices cover Codex (9 models incl. GPT-6.3-Astra), Claude Code (21), Grok Build (6), and Antigravity CLI (10 incl. Gemini 4) when `model-prices.json` has no matching entry (you can write `{"models":{}}`). Non-USD currencies and monthly budgets still require `model-prices.json`. Negative prices fail on load. Partial totals populate `priced_subtotal`; check `total.complete` and `total.unpriced`. `--since` / `--until` must be valid ordered dates.
- **Audit & state fail-closed behavior**: Unreadable/corrupted provenance (`carries`), `evidence`, index provenance in `.cpt/index.db`, judgment records (`settled.json`, `engines.json`, `stats.json` >`16 MiB`), or prior-refusal files (`keys-refused.json`, `keys-shadow-asked.json`) are no longer treated as empty — CPT refuses and prompts repair (`cpt audit verify` or `cpt judgment stats`). Unreadable labels prevent boxed shells from opening.
- **Person vs. session check**: If a person-only command is refused, check `cpt caller` (`unclear = "launches"` means inspect `.cpt-root.toml` and `.cpt` permissions/type; `unclear = "parents"` means OS parent inspection failed). Indeterminate callers are treated as sessions.

## Autonomy, Keys & Doubtful-Decision Alerts

- **Autonomy templates** ([autonomy.md](../reference/autonomy.md#external-templates)): Place custom templates under `<config>/templates/autonomy/<name>/` and inspect with `cpt autonomy templates`. `--replace` never overwrites existing policy or control packs with the same name.
- **Time zone offsets**: Offsets in `autonomy.toml` and `--tz` allow only one leading sign (e.g., `-01:30`, not `+-01:30`).
- **Nonce-tagged key verdicts**: Autonomy rule keys (read-only roles) and answer keys must reply with a nonce-tagged line (`VERDICT <nonce>: OK`, `ANSWER <nonce>:`, `ESCALATE <nonce>:`). Bare `OK` responses are retried once and then escalated to the person.
- **Keyed writes & `tick`**: Writes held by a keyed rule are evaluated automatically by `cpt matter tick` and `cpt autonomy tick`.
- **Decisions-bound `ask_person` (`decides`)** ([queue.md](../reference/queue.md#ask)): Questions tagged with `decides` can only be answered by a person at a terminal; rule keys and channel replies cannot record them as decisions.
- **Human-written context & `carries` isolation**: Human notes and ordinary session Q&A flow to subsequent tasks, reviewers, and keys. Cross-compartment (`carries`) questions and answers are never forwarded — only a notice that such a question exists in `cpt queue` is passed.
- **Stale matter writes closed automatically** ([process.md](../reference/process.md)): Waiting writes left behind after a matter ends or exits the requesting state are closed (`by = "cpt"`) on the next tick, provided the request fingerprint matches and is unchanged.
- **Doubtful-decision alerts (`doubtful.toml`)**: CPT queues a one-time `inform` notice (and `event = "doubtful"` audit row, listed by `cpt autonomy doubtful`) for:
  - `went-ahead`: proceeded after a key did not say OK
  - `keys-disagree`: keys for the same rule disagreed
  - `write-not-asked`: irreversible write occurred while the matter was held, ended, or in another state
  - `notes-changed`: irreversible write occurred after matter notes changed since the key read them
  - `over-daily` / `out-of-scope`: invariant violations if a rule exceeds its limit or scope
  - Customize via `<config>/doubtful.toml` (`off`, `[route]`, `[[pattern]]`) and accept with `cpt ext accept` (`config` rules cannot accept it; `went-ahead` stays active until human acceptance).

## Signal Handling & Process Cleanup

- **Interrupts exit `130`**: `cpt ask`, `cpt loop run`, `cpt-eval`, `cpt talk`, `cpt capture-camera record`, `cpt capture-window record`, and `cpt capture-audio capture` catch `SIGINT`, `SIGTERM`, and `SIGHUP` (Ctrl-C / console close on Windows), perform graceful shutdown, record end status, and exit `130` (previously `143` on `SIGTERM`). Callers such as `meeting-tick` must stop on `130` instead of retrying. A second signal exits immediately with `130`. `SIGKILL` cannot be caught; commands launched under `nohup` or backgrounded in shell scripts keep default/ignored signal handling.
- **Process groups**: `cpt ask` closes agent stdin (10 s grace on session close), terminates the agent's process group (`SIGTERM` then force-kill after `2 s` on interrupt), and cancels in-flight turns where supported (`session/cancel` for ACP, `turn/interrupt` for Codex). Windows uses `taskkill /F /T`.
- **Talk peers**: Peers started via `talk_start` stay in the starter's group until logged, then head their own group so `cpt ask` close/interrupt and sweep (`cpt run`, `cpt sessions`, `cpt close`) reliably stop them (verifying PID start time). `talk_end` cuts in-flight turns and drops queued messages instead of waiting up to `600 s`.
- **Boxed terminals (`terminal_start`)**: On macOS and Linux, `cpt mcp` attaches a watcher (`cpt __watch`) to the terminal's process group so terminals and their 1-hour lifetime stop within ~0.5 s even if `cpt mcp` is force-killed. Windows terminals have no force-kill watcher; use `cpt loop` for services that should outlive `cpt mcp`.
- **Capture shutdown**: Video/window recordings flush the final segment (`end_reason = "stopped"`). Audio capture saves recorded samples with `closed_early: true` if stopped cleanly; driver commands must `exec` the capture binary directly (without wrapping in `sh -c`) so stdout closes within `500 ms` of stop.
- **Loop & eval timeouts**: `loops.toml` `timeout` and `cpt-eval` send `SIGTERM` first and wait up to `10 s` before `SIGKILL`. `cpt-eval` preserves `.out`/`.err` for interrupted scenarios.
- **Pending signal gaps**: Audio `stream`/`stream-mono`, playback, `probe`, and Windows `cpt mcp` force-killed terminals do not yet install signal cleanup.

## Rule-Driven Updates (`updates.toml`)

- Define `[update.<name>]` in `<config>/updates.toml` (`target`, pinned `provenance` + `provenance_sha256`, `base`, optional `wait`, `compartment`, `start`, `settings`, `self_test`), accept with `cpt ext accept`, and add an `autonomy.toml` rule with `decision = "update"`, `compartment = "*"`, `what = ["<name>"]`.
- `cpt update run <name>` replaces targets atomically under the loop lock, keeps `<target>.previous`, verifies startup, `settings` (`{"ok":true,"dropped":[]}`), and `self_test`, and automatically rolls back + holds `update:<name>` + notifies the queue on failure.
- Changes to `self_test` itself are held for one-time human approval with a line diff. Policy/grant files (`gate.toml`, `controls/`, `ext/`, `autonomy.toml`, etc.) cannot be update targets. Check status with `cpt update list`.

## Kits, Scoped Intake & Work Coverage

- **Kit detach / reattach** ([process.md](../reference/process.md#kit-placement)): `cpt kit detach <name>` moves only the kit's private folder (leaving shared processes, sources, skills, adopted settings, and active works intact). List detached kits with `cpt kit list detached`; restore with `cpt kit reattach <name>`.
- **Software-factory kit upgrades** ([kits/software-factory/README.md](../../kits/software-factory/README.md)): Processes can define `end` actions run once when a matter finishes or is abandoned (v11 releases worktrees after saving uncommitted changes to `work/removed/<matter>.patch`). Processes can also define `lift` actions (v13 automatically unholds matters blocked on a broken base once the base passes). Update `cpt` before adopting v13.
- **Scout rules** ([work.md](../reference/work.md#scout)): Creating Scout, changing roles/destinations, adding records, raising intervals/limits, or removing human-only terms requires human review. Out-of-range Scout settings no longer break compartment identification.
- **Scoped intake polling** ([work.md](../reference/work.md#poll-scope)): `cpt intake poll --compartment company-b` scopes intake, classification, unhold follow-up, Scout, and handoff to that compartment (still honoring approved cross-compartment routing). Run `cpt autonomy tick` separately for global ticks.
- **Triage & work tracking**: `cpt intake triage` sorts by earliest valid `YYYY-MM-DD` due date, then oldest intake record, then undated items last. Inspect registration rates, intervention rates, and revision proposals via `cpt-work-coverage` ([projects/workflow/README.md](../../projects/workflow/README.md)).
- **Shared core extraction**: Work/review prompt assembly and decision-ledger folding live in `cpt-work`; autonomy decision logic is pure in `src/autonomy/kernel.rs` (`decide`); intake classification parsing lives in `cpt-services`. CLI outputs and guarantees are unchanged.

## URL Redirects

- `cpt read` resolves URL redirects per RFC 3986 (supporting protocol-relative `//cdn.example/x`, uppercase `HTTPS://`, host preservation on pathless relative redirects, and query strings containing `/`).
- Every hop is still checked to ensure a public IP address before connecting. Redirects from `https://` to plain `http://` are refused (`redirects from https to plain http`).
