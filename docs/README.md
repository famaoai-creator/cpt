# CPT Documentation Hub

Central index for AI agents, operators, and contributors. Route directly to the single file you need.

## Task → Exact File (1-Hop Routing)

| If you need to… | Open this file |
|---|---|
| Identify allowed actions, exit codes, and files before acting | [Root README](../README.md) |
| Use CPT safely from an external AI via `cpt mcp --external` | [.agents/skills/cpt/SKILL.md](../.agents/skills/cpt/SKILL.md) · [external-client-mcp-bridge.md](changes/external-client-mcp-bridge.md) |
| Follow repository rules while editing `cpt` as an AI agent | [AGENTS.md](../AGENTS.md) |
| Answer a person's question about CPT, so they need not read documents | [answering-people.md](answering-people.md) |
| Run step-by-step commands as an AI agent | [recipes.md](recipes.md) |
| Plan or launch a task via `cpt do` / `start.toml` | [reference/start.md](reference/start.md) |
| Walk through creating, delivering, and accepting a work item | [getting-started.md](getting-started.md) |
| Check daily state, error kinds (`cpt.error/1`), holds, or filters | [operations.md](operations.md) |
| Inspect stable commands, flags, and churn rules (core contract) | [core-surface.md](core-surface.md) |
| Validate `cpt.<name>/<N>` JSON shapes | [schemas/](../schemas/) |
| Check architectural responsibilities across core/services/extensions | [core-model.md](core-model.md) |
| Build or register adapters, drivers, WASM, seams, or kits | [extending.md](extending.md) |
| Check limits, defaults, exit `130`, and upgrade steps | [changes/README.md](changes/README.md) · [changes/legacy-migration-notes.md](changes/legacy-migration-notes.md) |
| See what is implemented, planned, or decided about CPT itself | [development/README.md](development/README.md) |
| Verify invariants with model checks (`check_all.py`) | [formal/README.md](formal/README.md) |

## Feature Reference (`docs/reference/`)

These files are long. Each starts with a list of its sections: read that list, then only the section you need.

| Topic | Document |
|---|---|
| Guided entry (`cpt do`) & `start.toml` shelf | [start.md](reference/start.md) |
| Compartments, labels, agreements, provenance & audit log | [access.md](reference/access.md) |
| Starting agents (`cpt run`, `cpt ask`, API agent), cost & isolation limits | [agents.md](reference/agents.md) |
| Work items, intake, recipes, Scout & periodic loops | [work.md](reference/work.md) |
| Person queue, questions (`ask_person` / `decides`), messaging & retention | [queue.md](reference/queue.md) |
| Measuring how well queue answers went, and what each one is graded on | [queue-evaluation.md](reference/queue-evaluation.md) |
| Autonomy policy, shadow mode, keys, templates & Cedar packs | [autonomy.md](reference/autonomy.md) |
| Matters, declared processes, connector actions (`act`) & kits | [process.md](reference/process.md) |
| Filters, judgments, knowledge base & decisions ledger | [records.md](reference/records.md) |
| Agenda, typed definitions & devices | [agenda.md](reference/agenda.md) |
| Document, audio & image perception/generation tools | [media.md](reference/media.md) |
| Visual / window / camera capture | [visual-capture.md](reference/visual-capture.md) |
| Allowed connections & network rules | [network.md](reference/network.md) |
| MCP server, connectors, bridges & secrets | [connections.md](reference/connections.md) |
| Compartment expiry, handover, backup, restore & budgets | [lifecycle.md](reference/lifecycle.md) |

<a id="kits"></a>

## Workflow Kits (`kits/`)

| Goal | Kit(s) |
|---|---|
| Capture meeting minutes and track follow-ups | [meeting-minutes](../kits/meeting-minutes/README.md) → [action-tracker](../kits/action-tracker/README.md) |
| Triage incoming items and publish regular reports | [inbox-triage](../kits/inbox-triage/README.md) · [periodic-digest](../kits/periodic-digest/README.md) · [report-writing](../kits/report-writing/README.md) |
| Poll sources on a schedule | [scheduled-intake](../kits/scheduled-intake/README.md) |
| Review contracts, decisions, and compliance controls | [contract-review](../kits/contract-review/README.md) · [decision-conformance](../kits/decision-conformance/README.md) · [compliance-evidence](../kits/compliance-evidence/README.md) |
| Produce deliverables, knowledge, or software | [deliverable-factory](../kits/deliverable-factory/README.md) · [knowledge-factory](../kits/knowledge-factory/README.md) · [software-factory](../kits/software-factory/README.md) |
| Run a business of one in Japan: plan, quotes, invoices, bills, books, tax estimates | [business-plan](../kits/business-plan/README.md) → [solo-office](../kits/solo-office/README.md) |
| Give every compartment's AI these usage documents as a skill | [cpt-guide](../kits/cpt-guide/README.md) (built from `docs/`) |
| Have a separate AI propose the settings your AIs need, for your one-word answer | [settings-steward](../kits/settings-steward/README.md) |
| Hand off and close a client compartment | [customer-offboarding](../kits/customer-offboarding/README.md) |

To install and adopt one, see [Getting Started](getting-started.md#kits).

## Companion Programs (`projects/`)

| Category | Programs |
|---|---|
| **User interfaces & assistants** | [console](../projects/console/README.md) · [desk](../projects/desk/README.md) · [inbox](../projects/inbox/README.md) · [companion](../projects/companion/README.md) · [cpt-ai](../projects/cpt-ai/README.md) · [attention](../projects/attention/README.md) · [playground](../projects/playground/README.md) |
| **Workflow & operations** | [workflow](../projects/workflow/README.md) · [resume](../projects/resume/README.md) · [ops](../projects/ops/README.md) · [payment](../projects/payment/README.md) · [tax-slip](../projects/tax-slip/README.md) · [x402](../projects/x402/README.md) · [operator](../projects/operator/README.md) · [control](../projects/control/README.md) · [box](../projects/box/README.md) |
| **Domain & media services** | [meeting](../projects/meeting/README.md) · [voice](../projects/voice/README.md) · [documents](../projects/documents/README.md) · [knowledge](../projects/knowledge/README.md) · [calendar](../projects/calendar/README.md) · [mail](../projects/mail/README.md) · [browser](../projects/browser/README.md) · [connections](../projects/connections/README.md) |

## Release & Migration Notes

- [Change Notes Policy & Diff Command](changes/README.md)
- [External Client MCP Bridge (`cpt mcp --external`)](changes/external-client-mcp-bridge.md)
- [Legacy Release & Migration Notes](changes/legacy-migration-notes.md)

## Architecture, Extensions & Verification (Contributors)

| Document | Purpose |
|---|---|
| [Core Model](core-model.md) | Responsibilities of core, shared services, and extensions |
| [Core Surface Contract](core-surface.md) | Stable commands, flags, schemas, and churn metrics enforced by tests |
| [Development Policy](development-policy.md) | Design rules, safety invariants, and contribution standards |
| [Development checks](development-checks.md) | Select local tests and check downstream consumers |
| [Extending CPT](extending.md) | Extension points, ABIs, WASM/seam/driver contracts, and governed files |
| [Egress Enforcement](egress-enforcement.md) | Proxy-based network confinement design and OS limits |
| [Outer-Loop Operations](outer-loop-ops.md) | Running scheduled outer-loop operations around CPT |
| [Self-Improvement Loop](self-improvement.md) | Issue-to-PR feedback loop using `desk` and `software-factory` |
| [Formal Models](formal/README.md) | Model-checked invariants (`python3 docs/formal/check_all.py`) |
| [JSON Schemas](../schemas/) | Machine-readable contracts for `cpt.<name>/<N>` outputs |
| [Evaluation Harness](../eval/README.md) | End-to-end evaluations and pilots |

## Development Status, Roadmap & Decisions (Non-Normative)

> **For AI agents:** these describe how CPT itself is developed. Do not treat them as current CLI, flag, or schema specifications — verify current behavior against `docs/reference/`, [core-surface.md](core-surface.md), and [schemas/](../schemas/).

| Document | Purpose |
|---|---|
| [development/README.md](development/README.md) | What goes where, and the header every development document starts with |
| [development/status.md](development/status.md) | What is implemented today, with the code or test that shows it |
| [development/roadmap.md](development/roadmap.md) | What is planned, undecided, or waiting for a condition |
| [development/decisions/](development/decisions/) | One file per decision, with its reason |
| [development/notes/](development/notes/) | Design notes: research, alternatives and history |
| [reviews/](reviews/) | Code reviews as of a date |
