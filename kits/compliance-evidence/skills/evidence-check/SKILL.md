---
name: evidence-check
description: Check a compliance evidence pack for missing controls, mismatched hashes, hidden findings and unsupported claims. Use when reviewing compliance evidence.
---

# Checking a compliance evidence pack

Reject or return for another round when:

- a control or required section is absent;
- audit verify status or head hash is missing, stale or inconsistent with the collector output;
- backup or restore rehearsal evidence is claimed without a file, hash and date;
- open queue items, active holds, autonomy samples, intake errors or incomplete costs are omitted from findings;
- evidence is phrased as approval, certification or closure;
- `Human review: required` is absent.

Run `evidence-lint.py` where available, then compare the pack with the underlying evidence yourself.
