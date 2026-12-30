# Let external AIs save shadow rules, and let rules install skills and remove client entries

Writing what to delegate was left to the person, though an AI can write it better. Now an external AI can write the rules of its own compartment, and the person only decides which to put in effect.

- **`propose_autonomy` of an external MCP client saves shadow rules at once**, where a live rule lets it:

  ```toml
  [[rule]]
  decision = "external"
  compartment = "company-b"
  what = ["save-shadow"]
  mode = "live"
  daily = 10
  ```

  A shadow rule decides nothing: what it would decide is recorded beside what you decide. When the record is good, make it live in the Console or with `cpt autonomy mode <id> live`. The AI can propose this first rule too; you answer `apply` once. The rule carries who proposed it and why as a comment, and the audit log has `proposed_by`.
- Still proposed to you, with the reason told to the AI: a live rule, a rule with `key_record` (it runs its keys in the shadow too), a rule that would come before a live one and stop it, more than 5 rules at once, a 21st shadow rule of one compartment, and anything while another policy proposal waits for your answer. Rules for another compartment or for `"*"` are refused, as before.
- **Rules can take `cpt mcp install-skill` and `cpt mcp uninstall`**, for programs outside sessions. `what` names the operation: `install-skill`, `replace-skill` (`--force`: over a copy someone edited) or `uninstall`. The two for skills need `compartment = "*"`, since a skill is for the whole machine. `uninstall` ends the client's grant, so it is decided for that grant's compartment and only in its tree. Issuing a grant and `cpt mcp revoke --all` stay the person's.

## What changes for you

Nothing until you write such a rule: rules written before take none of these operations. The `autonomous` template now has the `save-shadow` rule, so a policy written from it by `cpt autonomy init` lets external clients save shadow rules; delete the rule if you want to see each proposal first. A control pack or a Cedar forbid on `external` stops all of it.

A program that reads the text answered by `propose_autonomy` may now read "saved in the shadow as r-…" instead of "proposed as p…".
