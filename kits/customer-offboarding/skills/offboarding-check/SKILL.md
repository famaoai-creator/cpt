---
name: offboarding-check
description: Check a customer offboarding pack for missing inventory categories, handover evidence, unresolved work and unsafe close recommendations. Use when reviewing offboarding.
---

# Checking an offboarding pack

Reject or return for another round when:

- any policy inventory category is missing or hand-waved;
- a handover artifact has no path, source or sha256;
- open Work, unsent items, access or retention are unresolved but the pack recommends closure;
- customer disclosure boundaries are not addressed artifact by artifact;
- deletion, revocation, notification or closure is described as already performed;
- `Human decision: required` is absent.

Run `offboarding-lint.py` where available, then independently check whether the evidence really supports the recommendation.
