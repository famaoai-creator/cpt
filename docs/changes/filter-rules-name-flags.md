# A filter rule clears a flag only when it names the flag

A `filter` rule now names what is only flagged as `flag:<kind>`, apart from what is held, which it still names by its kind: `what = ["card", "flag:injection"]`.

**Fixed:** a rule written for held content (`what = ["injection"]`) also cleared the flag of content that was not held, and a `knowledge` or `publish` rule then promoted it or published the kit. Flagged content was meant to be the operator's to carry on unless they say otherwise.

**What stops working:** `cpt filter pass` by a rule on content with a flag, when the rule names only the kind. It fails with `no rule delegates it`, and the operator decides. To let the rule clear the flag too, add `flag:<kind>` to its `what`; `cpt filter list` shows each finding and its verdict. A policy with `flag:` entries does not load in an earlier cpt.

- What looks like a secret, or could not be checked, is still no rule's, with `flag:` or without.
- If another stage found more in the same content after the rule was asked, nothing goes through.

See [Records](../reference/records.md#filter-flag).
