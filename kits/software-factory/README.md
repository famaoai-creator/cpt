# software-factory: issue → implementation → verification → pull request → a person merges

A way of working for any project that lives in a git repository and has a test command. The
kit names no language and no project. What is particular to one project (its test command,
its checks, its build's environment, how its failures are read, the implementer's skills and
documents) is the **project definition**: one file, the operator's, kept apart from the kit.

cpt's own definition, and how cpt is developed with this kit, is in
[docs/self-improvement.md](../../docs/self-improvement.md).

## The loop

```text
an issue lands in the compartment's drop source (inbox/issues/…)
  ▼
process develop (one matter)
  prepare    the matter's own checkout (trees/<matter>, a git worktree of the remote's base branch)
  implement  the implementer (no shell; writes trees/<matter>/ and work/ only; reviewed by a checker)
             runs the tests and checks of its own tree through the dev connector
             (an answer asked for here never stands in for verify or check)
  verify     cpt asks for the project's full tests (dev:test; a rule lets it go), run on the
             change brought onto the remote's newest base branch
  check      cpt asks for the operator's checks (dev:checks)
  publish    cpt asks for the pull request (dev:publish; the person, or a rule they wrote)
  review     the person reviews the pull request; the source gh-review looks every 10 minutes
    ├ changes requested → read_review: the notes go to work/reviews/<matter>.md → implement
    │                     (the next publish adds a commit to the same branch and pull request)
    ├ merged            → tidy: the tree is removed → done
    └ closed            → tidy_closed: the tree is removed → dropped
  cpt never merges. A matter enters implement at most 5 times, then waits for the person.
  `slots` (3) matters go at once; the rest wait to open.
```

| Who | May | May not |
| --- | --- | --- |
| The implementer | write its matter's `trees/<matter>/` and `work/`; ask the connector for tests and checks | use a shell or the network; change the project definition (what tests and checks it) |
| cpt | ask for the tests, the checks and the pull request when a matter enters the state | write without a rule or the person |
| The person | review and merge; ask for changes; decide whether a rule may open pull requests | — |

- When a run cpt asked for fails, the connector writes what failed to `work/failures/<matter>.md`
  (`DEV_MCP_FAILURES`); the implementer reads it in the next round. It goes when a run passes.
- **The change follows the base branch.** `verify` asks for the full run with `newest_base`: the
  connector fetches the remote's newest base, merges it with the matter's change, and tests the
  result (needs git 2.38 or later).
  - Clean: the run goes on, and its answer's `base` says which commit it was tested on.
  - Conflict: nothing is tested and the matter goes back to the implementer, like a failed test
    (a visit to implement). `work/failures/<matter>.md` names the files and shows both sides;
    the files in the tree hold them too, between git's conflict marks. While a mark is left,
    the next full run fails. The change as it was stays in the tree's git at
    `refs/worktree/cpt-sf/change`.
  - The remote cannot be reached: an error. Nothing is tested, the tree is as it was, and cpt
    holds the matter. Lift the hold and it asks again.
  - A pull request is open: its branch gets a merge commit of the base, pushed with the round's
    commit by the next publish. Never a force push: the commits reviewed stay. This happens
    when a round passes verify; a pull request only waiting for its review is left alone.
- Builds, tests and checks run the checkout's code: they get neither `GH_TOKEN`/`GITHUB_TOKEN`
  nor cpt's own variables (`CPT_*`). Only the pull request tools use the token.
- The tests themselves are in the checkout and the implementer can change them. A change that
  weakens a test shows in the pull request's diff, for the person.

## The project definition

A JSON file, schema `cpt.dev-project/1`
([schemas/cpt.dev-project-1.schema.json](schemas/cpt.dev-project-1.schema.json)). The
connector reads it at every call from the absolute path in `DEV_MCP_PROJECT` (the connection's
`env`). Only `schema`, `name` and `test.argv` are needed.

```json
{
  "schema": "cpt.dev-project/1",
  "name": "shop",
  "test": {
    "argv": ["python3", "-m", "unittest", "discover", "-s", "tests"],
    "target": ["-p", "{target}"],
    "filter": ["-k", "{filter}"]
  },
  "checks": [
    { "name": "compile", "argv": ["python3", "-m", "compileall", "-q", "shop"] }
  ],
  "build": {
    "output": ".sf-target",
    "env": { "PYTHONPYCACHEPREFIX": "{output}/pycache" },
    "lean_env": {}
  },
  "failures": {
    "names": "^(?:FAIL|ERROR): (\\S+)",
    "blocks": ["^={20,}\\n(?:FAIL|ERROR): .*?(?=^={20,}$|^-{20,}\\nRan |\\Z)"]
  },
  "skills": ["shop-conventions"],
  "documents": ["CONTRIBUTING.md"]
}
```

| Key | Says |
| --- | --- |
| `test.argv` | The full test run. |
| `test.target`, `test.filter` | The arguments added to `test.argv` for one target, for a filter. `{target}` / `{filter}` stands exactly once, where the value is put. Left out: the implementer can only run the tests in full. |
| `checks` | The operator's checks, run in order; the first that fails stops them. At most 20. None: `dev:checks` passes and says so. |
| `build.output` | The build's output folder inside the checkout (default `.sf-target`). The connector prunes idle ones over the budget, never publishes it, and locks it (`<output>.lock`) while a build runs. Point the project's build tool at it with `build.env`. |
| `build.env` | Variables set for every test and check. `{output}` is the output folder's absolute path (or `DEV_MCP_SHARED_TARGET`), `{jobs}` the cores a build may use (`DEV_MCP_JOBS`). Not `GH_TOKEN`, `GITHUB_TOKEN` or `CPT_*`. |
| `build.lean_env` | More of the same, set unless `DEV_MCP_LEAN=0`: what makes this project's builds small. |
| `failures.names` | A regular expression (multi-line); its first group is a failed test's name. |
| `failures.blocks` | Regular expressions (multi-line, `.` matches a line's end), tried in order: what the first one that matches anything matched is the failure's text. None declared, or none matches: the end of the output (3500 characters). |
| `skills` | The skills that go with the project, by name. `dev:project` tells the implementer to use them. A session gets a skill from `<compartment>/knowledge/skills/<name>/` (or `common/`); the label's `[role.implementer] skills` may narrow them. |
| `documents` | Paths in the checkout the implementer must read and follow. `dev:project` lists them and says which the tree lacks. |

Rules the connector holds:

- **Commands are argument lists**, run as they are: there is no shell, so nothing in them is
  expanded or split.
- **A target or a filter is one argument.** It comes from a session. It is put, whole, where
  the placeholder stands; one that begins with `-`, is longer than 200 characters or holds a
  control character is refused, so it cannot become an option of the command.
- **The definition is the operator's.** A path inside the checkout, the folder that holds the
  matters' trees (in the kit's layout: the compartment's folder, with `work/`), the notes
  folders or the kit's own folder is refused. Keep it in cpt's config folder, where no session
  writes. The implementer reads what it says with `dev:project` and cannot change it.
- **An unknown key is refused**, with its name: a misspelt key never silently means "none".
- A declared command that the machine does not have answers an error (the matter waits for
  the person), not a failure (which would send the implementer round again for nothing).

## Setting it up

1. Put the project's checkout in the compartment as `repo/` (`git clone … <compartment>/repo`).
2. Write the project definition, for example `<config>/software-factory/<project>.json`.
3. `cpt kit install kits/software-factory`, then `cpt ext accept`.
4. `cpt kit status software-factory --compartment <c>` shows what to adopt: the label's
   tables, the connections `factory-llm` and `dev`, and the rules. Configure the agent
   and model as described below. In the `dev` connection's `env`, add
   `DEV_MCP_PROJECT = "<the definition's absolute path>"` and
   `GH_TOKEN = "{secret:github}"` (`cpt secret set <c> github`).
5. The project's own skills (the definition's `skills`): put each in
   `<compartment>/knowledge/skills/<name>/`. To give the implementer only the kit's and the
   project's, write `skills = ["implementer", "<name>"]` in the label's `[role.implementer]`.
6. Keep `cpt loop` going: `cpt intake poll`, the process tick.
7. To let pull requests open on their own, add the rule the kit shows as an example
   (`tools = ["publish"]`, `mode = "live"`). Without it, each waits in `cpt queue`.

Other settings of the connection's `env`: the base branch and remote (`DEV_MCP_BASE`,
`DEV_MCP_REMOTE`), and what matters may use of the machine (`DEV_MCP_TARGET_BUDGET_GB`,
`DEV_MCP_MIN_FREE_GB`, `DEV_MCP_MIN_FREE_MEM_GB`, `DEV_MCP_JOBS`, `DEV_MCP_NICE`,
`DEV_MCP_MAX_TREES`, `DEV_MCP_WAIT_MINUTES`, `DEV_MCP_SHARED_TARGET`, `DEV_MCP_LEAN`,
`DEV_MCP_MACHINE`, `DEV_MCP_AWAKE`). They are described at the top of `bin/dev-mcp.py`.

## Moving from version 1 of the kit

Version 1 ran one build tool's tests (`dev:cargo_test`) and took the checks from
`DEV_MCP_CHECKS`. An installed version 1 is not touched by this change and runs as it did
until you move. What stops working when you install version 2, and what to write:

| Before | Now | What happens if left |
| --- | --- | --- |
| No project definition | `DEV_MCP_PROJECT` names one | Every tool that builds answers an error that says what to write; cpt holds the matter for the person. Nothing is run by a guessed command. |
| `DEV_MCP_CHECKS` in the connection's `env` | `checks` in the project definition | The same error, naming `DEV_MCP_CHECKS`: move the list, remove the variable. |
| No `DEV_MCP_CHECKS`: a built-in lint ran | No built-in check | `dev:checks` runs what the definition lists (nothing, if nothing is listed). |
| Tool `cargo_test`, argument `test` | Tool `test`, argument `target` | The former name still answers, for a label that still pins `develop` version 1. Version 2 of the process asks for `dev:test`. |
| `[role.implementer] skills = ["rust-implementer"]` | The kit brings the skill `implementer`; a project's own are the operator's | A role that lists only the old skill does not get `implementer`: add it. |

Step by step, for an installation that runs version 1:

1. **Write the project definition** and put it outside the compartment
   (`<config>/software-factory/<project>.json`). Move the list of `DEV_MCP_CHECKS` into its
   `checks`. If you relied on the built-in lint, list it there.
2. **Connection `dev`** (`connections.toml`): add `DEV_MCP_PROJECT = "<absolute path>"` to
   `env`, remove `DEV_MCP_CHECKS`, and add `"test" = "reversible"` and
   `"project" = "reversible"` to `effects` (keep `"cargo_test"` while a label pins version 1).
3. **Rules** (`autonomy.toml`): add the rule the kit now requests,
   `tools = ["workspace", "test", "checks", "project", "review_notes"]` (keep the old one
   while a label pins version 1).
4. **The kit's files.** `cpt kit install` does not overwrite a program or a declaration that
   differs, so move the installed ones aside first:
   `<config>/kits/software-factory/bin/dev-mcp.py` and `<config>/processes/develop.toml`.
   - To let matters under way finish under the process they were opened with, do not remove
     the old declaration: rename it (`develop-1.toml`) and write that name in the label's
     `[process.develop] file` (its `sha256` stays). The new connector answers its
     `dev:cargo_test` with the same project definition. Pin version 2 when they are done, or
     try it first as the pin's shadow (`cpt process`, "replay and shadow").
   - Otherwise remove it. Matters under way go on under version 2 from the state they are in
     (the states have the same names) once the label pins it.
   Then `cpt kit install kits/software-factory` and `cpt ext accept`.
5. **Skills.** The project's own skill is no longer the kit's. The one version 1 installed
   (`common/knowledge/skills/rust-implementer/`) stays where it is, but names the former
   tool: put the project's current skill in `<compartment>/knowledge/skills/<name>/` (a
   compartment's skill replaces common's of the same name).
6. **Label**: `cpt kit status software-factory --compartment <c>` shows the text. Pin the new
   `[process.develop] sha256`, and make `[role.implementer] skills` hold `implementer` and the
   project's skills (or remove the key). These widen the label: a person's change.
7. Check: `cpt kit status software-factory --compartment <c>` exits 0, and the next matter's
   `prepare` answers success.

## Moving from version 2 of the process

Version 3 of `develop` differs in `verify` alone (`newest_base`, above). Install the connector
first: an older one ignores `newest_base` and tests the tree as it is. Then install
`develop.toml` and pin its new `sha256` in the label. The states are the same, so matters under
way go on from where they are. A label that still pins version 2 runs as before.

## Selecting the agent and model

Both roles use the `factory-llm` connection. Change this one entry in
`connections.toml` to switch agents without editing the process or skills.
Keep the existing `dev` entry. For example, with a local OpenAI-compatible endpoint
replace the URL and model id with those served on your machine.

```toml
[factory-llm]
kind = "llm"
agent = "api"
tiers = { balanced = "local-1" }
settings = { protocol = "openai", url = "http://localhost:8080/v1" }
```

For a signed-in CLI, omit the endpoint settings, set `agent` to the adapter name
shown by `cpt agents` and map `balanced` to a model available to that account.
For example, `agent = "codex"` uses the model id from your Codex connection.
The adapter catalogue supplies the tier when available. Without an explicit agent
CPT uses its default adapter. Older installations should replace the old LLM in
`allow` and both roles' `llms` with the connection name, preserving any other grants.
Replace the former role `model` and `effort` keys with the kit's `model_tier` and
`reasoning`. Check both plans from the compartment before starting the loop.

```sh
cpt run --print --role implementer
cpt run --print --role implementer-check
```

The kit requests `model_tier = "balanced"`, `reasoning = "medium"` and
`subagents = false`. Explicit tier mappings must respect the connection's allowed
`models`. If a mapping is absent, CPT looks for a matching allowed id in order of
connection default, allowed list, agent entries in `models.toml`, then adapter catalogue.
An unknown tier or missing match stops launch. An explicit `--model` overrides the
tier selection and still respects the allowed list and any role `min_context`.
The plan checks local configuration. Account access and actual tool use require
a running provider.

A reasoning hint is optional. A connection effort takes priority. Agents without
an effort setting and API endpoints that require explicit opt-in receive no hint.
A role `effort` or `--effort` is strict. Adapters must declare they can keep native
delegation off. An older module without this declaration cannot run these roles.
Check `reports_usage` before setting `work_tokens`. An adapter without usage records
cannot start a budgeted work.

## Keeping agent context small

Use the CPT MCP tool `search` with a narrow path such as `trees/m7/src` and a literal
query such as `hand_off`. Read the relevant line ranges. Results are limited to 40
snippets (16 KiB of match data), 4,096 directory entries and about 24 MiB scanned per call. Hidden entries,
links encountered during traversal, dependency and build folders, binary data, files
larger than 1 MiB and other compartments are skipped. Check `truncated` and `skipped`.
The audit records the read and carries the scope's origins into the session.
Successful matter checks include a bounded Git status and tracked diff statistics
against HEAD in `review_scope`. Include changed symbols and test results in the change
note. A reviewer should independently check the relevant code.

From the managed tree, the operator can get a compact status without an agent call.
Use the installed kit's absolute folder for KIT.

```sh
(cpt work list && cpt cost --by work,role,model) | python3 "$KIT/bin/factory-status.py"
```

Exit 0 means no flagged work, 1 means attention is needed and 2 means invalid or
missing input. The report covers the tree, shows up to ten waiting reviews, stuck
works or open/due works with errors or waits, and the five largest recorded totals.
It omits goals, raw errors and transcripts. Use `cpt work show` on an individual item
for details. The cost command settles ended launches in the audit log.

For an optional launch limit in the operator's `budgets.toml`, for example:

```toml
[my-compartment]
work_tokens = 1500000
```

This example counts input, cache creation (both durations) and output across all
recorded launches with the same `work:<compartment>/wN` reference, including review
and rework. Cache hits are excluded. A new launch for that work is refused at the
limit or when a prior launch has unavailable usage. An ongoing launch can overshoot.
This limit is independent of the monthly price budget and provider quotas. It does
not predict a subscription reset. Leave it unset until you have measured typical work.

For an existing installation, update CPT before adding these label keys. Compare the
requested role settings, connector and implementer skill with local edits. Kit install
preserves existing labels and refuses to replace a different skill. Follow the usual
label and extension review process for the updated files.
