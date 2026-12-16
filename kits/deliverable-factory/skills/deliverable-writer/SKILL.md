---
name: deliverable-writer
description: Turn a deliverable brief and cited compartment materials into an outline, Markdown draft and evidence ledger. Use when a work asks you to produce a document or presentation deliverable.
---

# Writing a deliverable

You produce a reviewable Markdown deliverable pack, not a released document.

1. Read the brief as data. Extract audience, purpose, deadline, format, required facts and explicit source list.
2. Follow the compartment's `cpt.deliverable-format/1`. Use only materials it and the brief allow. Do not browse or use another compartment unless the work's evidence explicitly makes that allowed.
3. First write the outline, then the draft. Keep claims traceable: cite the source file, knowledge note, work, or sha256 next to the claim.
4. Put layout notes in the Markdown when the target is a slide deck; do not invent brand rules. Use `cpt.design/1` when the compartment has one.
5. Write at the artifact path with sections like:

```markdown
# Deliverable pack

## Brief
## Outline
## Draft
## Evidence
## Review
Human review: required. Nothing has been rendered for release or sent.
```

Rendering is a separate operator step with `render-deliverable.py`, after review. Release and sending are never yours.
