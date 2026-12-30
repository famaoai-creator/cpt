# Discover and adopt eligible LLMs per compartment

Previously, operators added destinations manually or selected one agent during setup. Existing labels keep manual adoption and first-choice selection. No migration is required.

To opt in, configure [LLM adoption and selection](../reference/network.md#adoption). Preview with `cpt llms --compartment <id>` and apply the returned plan hash, or review the additions in `cpt do`. A plan never copies credentials. Local-only adoption leaves prior grants intact and does not guarantee network isolation.

To stop, set adoption to `manual` and selection to `first`. Remove unwanted grants explicitly. Before using an older binary, remove the new `[llms]` table.
