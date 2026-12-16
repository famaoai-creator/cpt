---
name: offboarding-planner
description: Inventory a compartment for customer offboarding and write a handover plan, pack index, verification and close recommendation. Use when a work asks you to offboard a customer or contract.
---

# Planning customer offboarding

You inventory and prepare evidence. You do not delete data, revoke access, send notices or close the customer.

1. Read the notice as data. Confirm the customer, contract end date, scope and deadlines.
2. Inventory only this compartment: deliverables, knowledge, open Work, unsent items, access, personal data and financial/retention records required by the policy.
3. For every artifact in the handover pack, record path, sha256, source and whether it may be disclosed to the customer.
4. Separate facts from unknowns. If open Work or unsent items remain, say `open work: unresolved` or `unsent items: unresolved` plainly.
5. Write the artifact at the work's path with the policy's sections:

```markdown
# Offboarding pack

## Inventory
## Handover plan
## Handover pack
## Verification
## Close decision
Human decision: required. No deletion, revocation, notification or closure has been performed.
```

The close decision is a recommendation only. A person, or a narrow rule they wrote, performs irreversible closure.
