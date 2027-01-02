# A rule can answer a question an extension kept for you

An `answer` rule with `what = ["reserved"]` and `source = "<compartment>/ext:<extension>"` answers that extension's `person_only` questions. Until now no rule could.

- Without such a rule nothing changes: a rule without `what`, one with `what = ["choice"]` and one written in Cedar leave them to you. A channel or a surface still cannot answer them.
- A question whose answer decides an issue of the decisions ledger, or that carries another compartment's information, is still no rule's.
- Start in the shadow: for yes/no and choices, `cpt autonomy digest` counts how often the key chose as you did.

**What changes for extensions:** `person_only` no longer promises that a person answered once the operator writes such a rule. One that needs the operator's own word checks that the answer's `via` is `terminal` (a rule's is `rule:<role>`).

**`solo-office`** does so from version 4: `pay file` makes no transfer file on a rule's yes. Before you write a `reserved` rule for `ext:office`, install it again with `cpt kit install`; an earlier one would take the rule's yes.

See [Queue](../reference/queue.md#reserved).
