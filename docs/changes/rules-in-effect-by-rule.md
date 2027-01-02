# Rules inside the frame can be put in effect without asking you, for a time

A `rule` rule could only run in the shadow. A live one now puts proposed rules (`cpt autonomy propose`) in effect when they stay inside the [frame of rules](../reference/autonomy.md#rule-frame) you accepted:

```toml
[[rule]]
decision = "rule"
compartment = "company-b"
what = ["frame-add"]
mode = "live"
keys = ["checker"]            # roles that must each say OK
keys_in = "settings-checks"   # of another compartment
until_max_days = 14           # 1 to 90
```

- `cpt autonomy tick` asks the keys, writes the rules with the moment they are over (`until`), and tells you. From that moment they decide nothing; the next tick puts them back in the shadow.
- Asked of you as before: what is past the frame, what you took away or rejected, what a key did not say OK to, and more of what a rule already decides for a time. Setting the frame stays yours.
- To stop one: `cpt autonomy remove <rule>`. To keep one for good: `cpt autonomy mode <rule> live`.
- You may write `until = "2027-03-31T00:00:00Z"` in a rule of your own that names one compartment.

Also changed:

- `cpt autonomy propose` files rules that are all for one compartment under that compartment. They were filed under your personal compartment or the first one, so they were not marked against their own frame.
- The question on a proposed rule says so when the rule would decide nothing yet because one in the shadow comes first, and when you or a key turned the same down before.
- A `rule` rule in the shadow is asked only of proposals a live one could apply.

Nothing to do for existing files: nothing is put in effect unless you write the live rule. An earlier cpt refuses a policy with a live `rule` rule or with `until`, and decides nothing by rule until they are taken out. See [Rules in effect for a time](../reference/autonomy.md#frame-add).
