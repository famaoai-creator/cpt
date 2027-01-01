# Start from What You Want Done (`cpt do`)

`cpt do` lets you describe the outcome you want without needing to know about compartments, kits, labels, definitions, or intake sources up front.

```sh
cpt do                                         # choose from available tasks
cpt do "write the minutes" meeting.txt         # pass an input file
cpt do "weekly status draft for leadership"    # some tasks only need words
```

- [How It Works](#how-it-works)
  - [When a file and task keywords point to different workflows](#when-a-file-and-task-keywords-point-to-different-workflows)
- [Plan Steps](#plan-steps)
- [Supported Inputs](#supported-inputs)
- [Programmatic Usage](#programmatic-usage)
- [Registering an Entry (`start.toml`)](#registering-an-entry-starttoml)
- [Verification](#verification)
- [Planning related tasks](#planning-related-tasks)

## How It Works

- **Only asks what a person must decide**: which task (if ambiguous), whose information it is (if multiple compartments exist), which AI to use (if multiple are found), which input file to use, and a single final confirmation.
- **Never guesses a compartment**: uses the current directory's compartment, `--compartment`, or the sole active compartment — because compartment choice determines who may read the input.
- **Planning is read-only**: nothing is written before confirmation. When executing, CPT re-plans and proceeds only if the plan hash matches what you approved.
- **No extra authority**: every step calls the same functions, checks, decisions, and audit logging as its standalone command.
- **Idempotent retries**: already-completed steps are skipped; submitting identical content twice creates one intake item and one work item.

### When a file and task keywords point to different workflows

If the highest scoring tasks cannot take the supplied file, the planner also offers the best keyword matches that accept input. For example, a request for minutes focused on decisions may also match a decision compliance check. At `choose`, select the intended outcome. An external assistant can repeat `do_plan` with the same request and file plus the selected `task`. An explicit task takes precedence. If no keywords match, the list is the full shelf. For ongoing work, check `cpt work list --compartment <name>` or the scoped MCP `work_list` when available. For new work, specify the problem, expected output and how to check it. See [handover routing](../changes/start-handover-routing.md).

## Plan Steps

| `step` | What it does | Underlying command & autonomy `decision` |
|---|---|---|
| `root` | Creates `~/cpt` if no managed tree exists (never reuses a non-CPT folder) | Human only (programs must run inside an existing tree) |
| `common` / `compartment` | Creates `common` or the target compartment (`my-work` if none exist) | `cpt new` (`new`) |
| `kit` | Installs the kit and accepts **only the files installed by this run** if unchanged since planning | `cpt kit install`, `cpt ext accept` (`config`) |
| `label` | Merges the kit's intake source, role, and LLM into `.label.toml` (stops on conflicts) | `cpt label edit` (`label`) |
| `define` | Installs the kit's starter definition if no required definition exists yet | `cpt def add` (`define`) |
| `give` | Places the input into `inbox/` | `cpt intake put` |
| `run` | Opens the work item and runs the AI to produce a draft | `cpt work run` |

Other unapproved config changes are reported in `notes` and are never auto-accepted.

## Supported Inputs

UTF-8 text (`.txt`, `.md`, `.vtt`, `.srt`, etc.), PDF, Word, PowerPoint, Excel, and HTML. Limits: `32 MiB` raw file size and `256 KiB` extracted text. Only text is extracted; unreadable sections (such as image-only pages) are noted in `notes`. Transcribe audio and video first.

For file-centric tasks (minutes, replies, contracts), only the file contents are passed to the AI — your prompt selects the task, and specific edits happen during review (`rework`). For reports or proposals (`words = true`), your prompt and file are combined.

If a compartment already uses a default AI, `--llm` must match that destination. A different allowed connection cannot override the default in this workflow. Check the destination before retrying. Choosing a different AI during first setup is still supported.

## Programmatic Usage

Outside an interactive terminal, `cpt do` prints [cpt.do/1](../../schemas/cpt.do-1.schema.json) on stdout:

1. Call `cpt do --what "<text>" [--file <path>]` and inspect `stage`. For `choose`, `where`, `llm`, `input`, or `conflict`, re-call with `--task`, `--compartment`, `--llm`, or `--file`.
2. When `stage` is `ready`, show `will` and `notes` to the person.
3. Re-call with the same arguments plus `--apply <plan_sha256>`. Pass `--no-run` to stop after opening the work item (continue later with `cpt work run`).

Special stages:
- `setup`: prerequisites must be decided before starting.
- `install`: a companion program is missing (instructions returned).
- `open`: a program can be launched directly (CPT prints how, without installing or executing it).

Programs without person authority (terminal or console grant) need live autonomy rules for each step's `decision` (`label` needs `what = ["widen"]`; `config` needs the kit's filenames in `files`). If a rule is missing, execution stops at that step while keeping earlier completed steps.

## Registering an Entry (`start.toml`)

Place `start.toml` inside a kit or project folder using [cpt.start/1](../../schemas/cpt.start-1.schema.json). The core discovers entries dynamically without hard-coding names:

```toml
schema = "cpt.start/1"
title = { ja = "議事録を作る", en = "Write the minutes of a meeting" }
gives = { ja = "文字起こしから、時刻の根拠つきの議事録の下書き", en = "Draft minutes from a transcript, citing times" }
words = ["議事録", "minutes"]          # ranked by total matched keyword length

[input]                                # task started from user input (kit)
source = "transcripts"                 # drop source requested by the kit label
needs = { ja = "会議の文字起こしのファイルを渡してください。", en = "Give the meeting's transcript." }
# words = true                         # words alone are sufficient

[starter]                              # default definition per required type
"cpt.minutes-format/1" = "examples/minutes-format.toml"
```

Items that cannot start solely from user input specify `setup` (prerequisites) or `[program]` (`name`, `args`, `install`) instead of `[input]`. Kits requesting connections or autonomy rules guide users to `cpt kit adopt` even when `[input]` is present.

The shelf is loaded from `<cpt-parent>/../share/cpt` and (when owned by the current user) `kits/*` and `projects/*` in the build source tree. Setting `CPT_SHELF` reads only that folder.

## Verification

`tests/start.rs` verifies end-to-end setup from an empty tree with one confirmation, idempotent re-runs, and rejection of altered plans or cross-compartment files. [docs/formal/boundaries/start_plan.py](../formal/boundaries/start_plan.py) model-checks that nothing other than the shown plan is accepted, including across concurrent changes.

## Planning related tasks

`cpt guide --compartment <c>` includes `kit_overview` for installed kits (up to 128 directory entries). Use `guide --kit <name>` for a single kit or if `kit_overview_unavailable` is set. Each row has a `next` step. Inspect broken manifests locally, review extensions, resolve conflicting intake sources, adopt missing requests and supply required definitions. `configured` covers these checks only. Check the role, AI connection, credentials, holds and delegation separately.

External MCP clients can use `kit_overview` with no arguments when advertised. It needs direct tools and destination egress. Only accepted installations with a matching adopted recipe label request appear. When `extensions_accepted` is true, optional `has_unadopted_kits` reports whether any other installed kit is present without naming it. The answer omits raw requests and paths.

A shelf entry may declare up to 16 unique `produces` and 16 `accepts` format identifiers. For example, the minutes and follow-up kits share `meeting-minutes-md`. The selected task's `handoffs` in `cpt do` and external `do_plan` list possible pairs with their direction, a matching format and whether the other task also matched the request. Verify acceptance, the actual format and destination policy before arranging a handoff. Applying the plan starts only the selected task. The [action tracker](../../kits/action-tracker/README.md) requires its own policy, ledger and schedule.

The optional `input.source_by_version` maps up to 16 kit version numbers (as strings) to intake names. The plan reports the resolved `source` when it loads the kit. A source serving another recipe still stops planning.

To route a request by declared owner, access and retention, use [compartment request planning](../../projects/workflow/README.md#依頼から区画を選ぶ). For multiple compartments, use the [operator templates](../../projects/workflow/README.md#区画とキットの構成を診断する).

The `work` profile includes both planning tools. A file supplied to `do_plan` must also pass destination and origin checks. The shelf matches every shared format by exact identifier. For example, `report-md.v1` and `report-md.v2` are distinct. A kit may explicitly accept both. An unversioned identifier retains its original meaning.

`handoff_chains` lists two successive candidate transfers starting at the chosen task, with three distinct tasks and two formats. For example, minutes → action tracker → report writing. Each stage requires a new accepted output and its own authorization. Both direct and two-step lists are limited to 64 candidates each. Check `handoffs_truncated` for omitted candidates. These hints do not verify document contents or supply the missing brief, policy or other inputs of the next task.
