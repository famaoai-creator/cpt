# A rule can let a program record a person's fact

A process's fact with `from = "person"` could be given only by the person at a terminal. A `move` rule that names the fact now lets a program outside sessions record it with `cpt fact record`:

```toml
[[rule]]
decision = "move"
compartment = "company-b"
what = ["fact:fix-issue/duplicate"]   # fact:<process>/<fact>, no wildcard
```

- Such a fact is recorded as `delegated` and can only end a matter. Where it would not end it now, or the matter, its process or its compartment is held, it is refused.
- Nobody checks what the program says. Use `from = "source:<id>"` for a fact cpt should read itself.
- Start in the shadow: nothing is recorded, and the rule's record is compared with the value you give.
- No rule written before records one: not without `what`, not with `*`, and not in Cedar. A pack forbids it with `forbid = ["move:fact:<process>/<fact>"]`.
- A policy with a `fact:` entry loads in an earlier cpt, and does nothing there.

Nothing to do for existing files. See [Processes](../reference/process.md#fact-by-rule).
