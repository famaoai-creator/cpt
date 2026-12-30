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

  A shadow rule decides nothing: what it would decide is recorded beside what you decide. When the record is good, make it live in the Console or with `cpt autonomy mode <id> live`. The AI can propose this first rule too; you answer `apply` once. The rule carries who proposed it and why (`proposed_by`, `why`, written by cpt), and the audit log has `proposed_by`.
- **The Console's delegation board shows what each rule covers**, who proposed it and why, on the card and again before you let it decide. Rules an AI wrote are marked, and new ones are named under what to do next.
- **`cpt autonomy remove <id>`** takes a rule out of `autonomy.toml`, also from the Console. It is the person's, and refuses a rule that is held.
- A rule made live says so when a shadow rule before it answers first (`kept_in_shadow_by`). It used to say it was live and keep asking you.
- A `close` rule in the shadow with `delete_data` no longer stops a live `close` rule from closing an ended compartment.
- Still proposed to you, with the reason told to the AI: a live rule, a rule with `key_record` (it runs its keys in the shadow too), a rule that would come before a live one and stop it, a rule that would take the place of one cpt has built in, more than 5 rules at once, a 21st shadow rule of one compartment, and anything while another policy proposal waits for your answer. Rules for another compartment or for `"*"` are refused, as before.
- **Rules can take `cpt mcp install-skill` and `cpt mcp uninstall`**, for programs outside sessions. `what` names the operation: `install-skill`, `replace-skill` (`--force`: over a copy someone edited), `remove-skill` (`uninstall --remove-skill`) or `uninstall`. The three for skills need `compartment = "*"`, since a skill is for the whole machine. `uninstall` ends the client's grant, so it is decided for that grant's compartment and only in its tree. Issuing a grant and `cpt mcp revoke --all` stay the person's.

## What changes for you

Nothing until you write such a rule: rules written before take none of these operations. The `autonomous` template now has the `save-shadow` rule, so a policy written from it by `cpt autonomy init` lets external clients save shadow rules; delete the rule if you want to see each proposal first. A control pack or a Cedar forbid on `external` stops all of it.

A policy with rules saved this way has the keys `proposed_by` and `why`; an older cpt refuses such a file, so take these keys out before going back to one. Proposed rules that write these keys themselves, or are more than 16 KiB, are refused.

A program that reads the text answered by `propose_autonomy` may now read "saved in the shadow as r-…" instead of "proposed as p…".
