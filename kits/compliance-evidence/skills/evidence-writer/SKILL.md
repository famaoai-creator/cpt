---
name: evidence-writer
description: Write a compliance evidence pack from collected CPT facts, backup state, restore rehearsal artifacts, holds, queue state and costs. Use when a work asks you to prepare an evidence pack.
---

# Writing a compliance evidence pack

You compile evidence; you do not change controls, close findings or certify compliance.

1. Read the request and the compartment's `cpt.evidence-pack-format/1`.
2. Use `evidence-collect.py` output when the operator provides it, plus backup/restore rehearsal artifacts and links/hashes in this compartment. Do not invent a successful rehearsal.
3. State audit verify status and head hash exactly. If the audit does not verify, the pack is a findings report, not clean evidence.
4. List active holds, open queue items, autonomy samples waiting, intake errors and incomplete cost data as findings. Do not hide them because they are expected.
5. Write at the artifact path with sections like:

```markdown
# Compliance evidence pack

## Scope
## Audit integrity
Audit verify: ok — head sha256: `<hash>`
## Autonomy and holds
## Queue and intake
## Backup and restore
## Costs
## Findings
## Review
Human review: required. This pack reports evidence; it does not approve or close anything.
```
