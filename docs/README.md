# CPT Documentation Hub

Central index for AI agents, operators, and contributors. Route directly to the single file you need.

## Task → Exact File (1-Hop Routing)

| If you need to… | Open this file |
|---|---|
| Identify allowed actions, exit codes, and files before acting | [Root README](../README.md) |
| Use CPT safely from an external AI via `cpt mcp --external` | [.agents/skills/cpt/SKILL.md](../.agents/skills/cpt/SKILL.md) · [external-client-mcp-bridge.md](changes/external-client-mcp-bridge.md) |
| Follow repository rules while editing `cpt` as an AI agent | [AGENTS.md](../AGENTS.md) |
| Run step-by-step commands as an AI agent | [recipes.md](recipes.md) |
| Plan or launch a task via `cpt do` / `start.toml` | [reference/start.md](reference/start.md) |
| Walk through creating, delivering, and accepting a work item | [getting-started.md](getting-started.md) |
| Check daily state, error kinds (`cpt.error/1`), holds, or filters | [operations.md](operations.md) |
| Inspect stable commands, flags, and churn rules (core contract) | [core-surface.md](core-surface.md) |
| Validate `cpt.<name>/<N>` JSON shapes | [schemas/](../schemas/) |
| Check architectural responsibilities across core/services/extensions | [core-model.md](core-model.md) |
| Build or register adapters, drivers, WASM, seams, or kits | [extending.md](extending.md) |
| Check limits, defaults, exit `130`, and upgrade steps | [changes/README.md](changes/README.md) · [changes/legacy-migration-notes.md](changes/legacy-migration-notes.md) |
| Verify invariants with model checks (`check_all.py`) | [formal/README.md](formal/README.md) |

## Feature Reference (`docs/reference/`)

| Topic | Document |
|---|---|
| Guided entry (`cpt do`) & `start.toml` shelf | [start.md](reference/start.md) |
| Compartments, labels, agreements, provenance & audit log | [access.md](reference/access.md) |
| Starting agents (`cpt run`, `cpt ask`, API agent), cost & isolation limits | [agents.md](reference/agents.md) |
| Work items, intake, recipes, Scout & periodic loops | [work.md](reference/work.md) |
| Person queue, questions (`ask_person` / `decides`), messaging & retention | [queue.md](reference/queue.md) |
| Autonomy policy, shadow mode, keys, templates & Cedar packs | [autonomy.md](reference/autonomy.md) |
| Matters, declared processes, connector actions (`act`) & kits | [process.md](reference/process.md) |
| Filters, judgments, knowledge base & decisions ledger | [records.md](reference/records.md) |
| Agenda, typed definitions & devices | [agenda.md](reference/agenda.md) |
| Document, audio & image perception/generation tools | [media.md](reference/media.md) |
| Visual / window / camera capture | [visual-capture.md](reference/visual-capture.md) |
| Allowed connections & network rules | [network.md](reference/network.md) |
| MCP server, connectors, bridges & secrets | [connections.md](reference/connections.md) |
| Compartment expiry, handover, backup, restore & budgets | [lifecycle.md](reference/lifecycle.md) |

## Workflow Kits (`kits/`)

| Category | Kits |
|---|---|
| **Meetings & follow-ups** | [meeting-minutes](../kits/meeting-minutes/README.md) · [action-tracker](../kits/action-tracker/README.md) |
| **Triage & reporting** | [inbox-triage](../kits/inbox-triage/README.md) · [periodic-digest](../kits/periodic-digest/README.md) · [report-writing](../kits/report-writing/README.md) · [scheduled-intake](../kits/scheduled-intake/README.md) |
| **Review & compliance** | [contract-review](../kits/contract-review/README.md) · [decision-conformance](../kits/decision-conformance/README.md) · [compliance-evidence](../kits/compliance-evidence/README.md) |
| **Creation & knowledge** | [deliverable-factory](../kits/deliverable-factory/README.md) · [knowledge-factory](../kits/knowledge-factory/README.md) · [software-factory](../kits/software-factory/README.md) |
| **Business of one** | [business-plan](../kits/business-plan/README.md) · [solo-office](../kits/solo-office/README.md) |
| **Lifecycle** | [customer-offboarding](../kits/customer-offboarding/README.md) |

## Companion Programs (`projects/`)

| Category | Programs |
|---|---|
| **User interfaces & assistants** | [console](../projects/console/README.md) · [desk](../projects/desk/README.md) · [inbox](../projects/inbox/README.md) · [companion](../projects/companion/README.md) · [cpt-ai](../projects/cpt-ai/README.md) · [playground](../projects/playground/README.md) |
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

## Design Notes & Concept Drafts (Non-Normative)

> **For AI agents:** Historical background and implementation plans only. Do not treat these as current CLI, flag, or schema specifications — verify current behavior against `docs/reference/`, [core-surface.md](core-surface.md), and [schemas/](../schemas/).

- [actor-delegation-concept.md](actor-delegation-concept.md) — 人間と AI の相互委任、面談メモの試作評価、正式な割り当ての判断条件
- [capability-use-concept.md](capability-use-concept.md) — ある拡張を、複数のプログラムが「あれば使う」ための宣言と突き合わせ
- [case-draft.md](case-draft.md)
- [companion-concept.md](companion-concept.md)
- [compartment-backup-restore-concept.md](compartment-backup-restore-concept.md)
- [compartment-config-simplification-plan.md](compartment-config-simplification-plan.md)
- [compartment-expiry-handover-concept.md](compartment-expiry-handover-concept.md)
- [console-day-ui.md](console-day-ui.md)
- [console-ux-design.ja.md](console-ux-design.ja.md)
- [desk-concept.md](desk-concept.md)
- [document-media-port-plan.md](document-media-port-plan.md)
- [ext-seam-alignment-plan.md](ext-seam-alignment-plan.md)
- [kit-sharing-concept.md](kit-sharing-concept.md)
- [knowledge-factory-plan.md](knowledge-factory-plan.md)
- [outer-loop-ops-improvement-plan.md](outer-loop-ops-improvement-plan.md)
- [payment-concept.md](payment-concept.md) — 支払いの依頼・手段・金額つきの委任を分ける設計案
- [voice-concept.md](voice-concept.md)
