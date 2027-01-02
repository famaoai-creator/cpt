# A frame for the rules AI proposes

You can now say how wide a rule AI may propose for a compartment, as you can for its label. Write `controls/rule-frames/<compartment>.toml` in cpt's config folder with the `[[rule]]` tables of `autonomy.toml`, each the widest that may be, and accept it (`cpt ext accept`).

- A proposal of rules then says in `cpt queue` whether it is `INSIDE the frame you set` or `OVER` it, and in what.
- The rules are held against it together with those already live for the same decision: `daily` and the `day` and `month` of `spend` are added up.
- It is a mark only. No rule takes effect by it, and you answer proposals as before.

Without such a file nothing changes. A file you already have at that path is now checked as a frame of rules when `cpt config put` writes it. See [the reference](../reference/autonomy.md#rule-frame).
