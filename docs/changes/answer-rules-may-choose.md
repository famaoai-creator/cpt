# A rule can answer an extension's yes/no and choice questions

An `answer` rule with `what = ["choice"]` and `source = "<compartment>/ext:<extension>"` answers that extension's `confirm` and `choose` questions. Until now no rule could.

- The key answers with exactly one of the options shown. Anything else (`no, not yet`) is no answer, and the question stays yours.
- In the shadow the key is asked too, and what it chose is compared with what you answer: `cpt autonomy digest` counts both. Start there, then `cpt autonomy mode <rule> live`.
- Rules you already have answer what they answered before: one without `what`, or written in Cedar, never chooses. A question marked `person_only`, or one carrying another compartment's information, is still no rule's.

See [Queue](../reference/queue.md#choice). Nothing to do unless you want it: an older cpt does not load a policy with such a rule.
