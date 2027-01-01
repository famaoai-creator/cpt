# Getting Started: Your First Compartment and Work Item

> **Want to start immediately?** Run `cpt do "write the minutes" meeting.txt` and CPT will plan the setup, ask for confirmation once, and launch the work ([Start from what you want done](reference/start.md)). Use this walkthrough to see each step by hand.
>
> **For AI agents:** Commands like `cpt new`, `cpt ext accept`, `cpt work review` (without `--auto`), `cpt def add`, and `cpt kit install` require a human at a terminal (or a live `autonomy.toml` rule / console grant). Do not retry them inside `cpt run`; hand the exact command back to the user.

CPT tracks each work item's goal, acceptance criteria, and submitted artifacts per compartment. In this guide you will create a compartment, open a work item, record artifact evidence, review it, and accept it — using dummy text with no AI login or automation required.

## Preview your first task

Ask your assistant or run `cpt guide` in the intended workspace. At `root` or `create`, the guide offers a preview before manual setup. At `allow`, it names the selected compartment in the preview. Try `cpt do --what "write meeting minutes" --json` with a short description. Choose whose work it is and check which AI would receive the input. A preview does not create a folder, issue a grant or test sign-in. Start the task interactively when ready. Connect an external client only if needed.

## 1. Create Your First Compartment

From the repository root on macOS or Linux (see [Install](../README.md#install) if `cpt` is not installed yet):

```sh
cargo install --locked --path .
cpt --version
repo="$PWD"
demo=$(mktemp -d) && cd "$demo" || exit 1
touch .cpt-root.toml
cpt guide
cpt new company-a
cd company-a
cpt guide
```

`.cpt-root.toml` marks the managed root directory, and `company-a` is your compartment. `cpt guide` advances `stage` from `create` to `allow` (or `extensions` if operator files need review first). Follow `manual` for step-by-step guidance. If you pause mid-way, run `cpt work list` and `cpt queue` inside the compartment.

- **Set up with your AI**: use [MCP setup](../projects/cpt-ai/mcp/SETUP.md) or the [local AI runner](../projects/cpt-ai/README.md) (`/status` inspects your environment without calling a model).
- **Use a GUI**: install [Console](../projects/console/README.md), then run `cpt-console init`, `cpt-console check`, and `cpt-console gui` from the managed root.

### When `cpt guide` Stops Early

- **`select`**: choose a compartment from `compartments` and pass `cpt guide --compartment company-a`. For nested compartments, move into the `folder` printed by `cpt guide`.
- **`connections`**: run `cpt connections list` in your terminal and compare against the compartment's `allow` list. Avoid pasting raw config errors into an AI prompt, as they may contain settings details.
- **`install`**: the named kit is not installed yet. See [Turn Repeatable Work into Kits](#kits) below.

## 2. Open, Evidences, and Deliver a Work Item

```sh
cpt work open --goal "Summarize cost savings" --artifact work/summary.md --ask "Are the numbers supported?"
cpt work list
```

In a fresh compartment the first work ID is `w1` (always use the `work` ID printed by `open`). `cpt work list` prints the `next` step. Write the artifact, hash it as evidence for criterion `0`, and deliver:

```sh
printf '%s\n' 'Reduced from 500 to 400: 100 saved.' > work/summary.md
cpt work evidence w1 0
cpt work deliver w1
cpt queue
```

`evidence` reports `ok: true`, `deliver` sets `status: delivered`, and the acceptance decision appears in `cpt queue`. Find delivered items with `cpt work list --status delivered`. If you edit an artifact before delivering, re-run `cpt work evidence`.

## 3. Review and Accept

```sh
cat work/summary.md
cpt work review w1
```

Confirm `500 - 400 = 100`. Answer `satisfied?` with `y`, `verdict` with `accept`, and leave the note blank (Enter). To request changes, answer `rework` with a reason.

```sh
cpt work show w1
cat out/summary.md
cpt queue
cpt audit verify
```

The work item is now `accepted`, the accepted artifact is in `out/summary.md`, the item has left `cpt queue`, and `cpt audit verify` returns `ok: true`.

## 4. Hand the Next Task to an AI Agent

Run `cpt llms` to inspect available LLMs, read [connections and `allow`](reference/network.md#allow) and [isolation limits](reference/agents.md#limits), then add only the connection names this compartment should use to `.label.toml` (for example, `allow = ["codex"]`).

Inspect the launch plan with `cpt run --print`, then sign in inside the compartment's isolated agent home: run `cpt run` and sign in there, or use the agent's own command (Claude Code: `cpt run --llm claude -- auth login`; Grok Build: `cpt run --llm grok -- login`, then `whoami` — its exit code stays 0 when signed out). (Detection and `--print` alone do not verify login or model access.)

Open a new work item targeting `work/next.md` and ask the running agent to write the summary there, then deliver and review as above. Once you define roles, you can dispatch tasks directly via [`cpt work run --role`](reference/work.md#run-work) or route conversations through [Desk](../projects/desk/README.md).

<a id="kits"></a>

## 5. Turn Repeatable Work into Kits

| Goal | Kit(s) |
|---|---|
| Capture meeting minutes and track follow-ups | [meeting-minutes](../kits/meeting-minutes/README.md) → [action-tracker](../kits/action-tracker/README.md) |
| Triage incoming items and publish regular reports | [inbox-triage](../kits/inbox-triage/README.md) · [periodic-digest](../kits/periodic-digest/README.md) · [report-writing](../kits/report-writing/README.md) |
| Poll sources on a schedule | [scheduled-intake](../kits/scheduled-intake/README.md) |
| Review contracts, decisions, and compliance controls | [contract-review](../kits/contract-review/README.md) · [decision-conformance](../kits/decision-conformance/README.md) · [compliance-evidence](../kits/compliance-evidence/README.md) |
| Produce deliverables, knowledge, or software | [deliverable-factory](../kits/deliverable-factory/README.md) · [knowledge-factory](../kits/knowledge-factory/README.md) · [software-factory](../kits/software-factory/README.md) |
| Run a business of one in Japan: plan, quotes, invoices, bills, books, tax estimates | [business-plan](../kits/business-plan/README.md) → [solo-office](../kits/solo-office/README.md) |
| Hand off and close a client compartment | [customer-offboarding](../kits/customer-offboarding/README.md) |

Example using `meeting-minutes` (shared skills live in `common`, readable by every compartment; skip `cpt new common` if it already exists):

```sh
cd "$demo"
cpt new common
kit="$repo/kits/meeting-minutes"
cpt kit check "$kit"
cpt kit install "$kit"
cpt ext status
cpt guide --compartment company-a --kit meeting-minutes
```

1. Run `cpt kit adopt meeting-minutes --compartment company-a` to merge the kit's requested settings into `.label.toml` and `connections.toml` (existing values are never overwritten; conflicts are reported) and queue any proposed autonomy rules in `cpt queue`. Confirm proposals there with `apply`.
2. Inspect every extension diff shown by `cpt ext status`, then run `cpt ext accept` in your terminal only after reviewing them.
3. Add a required definition (for practice, copy the example; customize it for real work):
   `cpt def add company-a "$kit/examples/minutes-format.toml"`
4. Run `cpt guide --compartment company-a --kit meeting-minutes` and confirm `extensions_accepted`, `kit.all_adopted`, and `kit.missing_required`. (`cpt kit status` exits `0` once label requests and required definitions are satisfied; AI login and extension acceptance are checked separately.)

Test intake without launching an AI:

```sh
cpt intake put company-a transcripts --name weekly.md --text '[10:00] Confirm quote next week.'
cpt intake poll --no-run --compartment company-a
cpt work list --compartment company-a
```

A `minutes@1` work item appears, confirming intake end-to-end.

## 6. Review and Tune Operations

Start by handling items yourself in `cpt queue`. Once repeatable decisions emerge, add rules in [shadow mode](reference/autonomy.md), compare them with `cpt autonomy digest`, and switch only proven rules to `live`. (Note that `cpt autonomy init`'s default template includes live rules — inspect `cpt autonomy templates` before applying.)

Review high-rework workflows via [Workflow coverage and history](../projects/workflow/README.md), and track estimated spend with `cpt cost --by compartment,month`. The demo tree stays in `$demo`; return to the repo with `cd "$repo"`.
