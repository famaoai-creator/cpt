# One way through every settings form, and the roles it needs made on the way

Setting up an extension in the Console could stop at the last step. The desk's form asked for roles the compartment did not have, sent the person to another page without a way back, lost what had been typed, and asked for the same compartment three times (state scope, entry, folder).

Every settings form (`console.form.json`) now goes the same way: install the form, fill it in, and **Save and apply**. The form shows which step is next.

- Adding a compartment's entry fills in a required field that has only one choice, such as its folder, and `[cpt] scopes`. Values already there are not changed.
- A form can say which label roles its program needs (`form.roles`, see the [Console README](../../projects/console/README.md)). When a compartment lacks them, **Make the roles** shows what they may do, and adds them after confirmation. Existing roles are not changed.
- Unsaved input stays while other settings pages are open, until the settings window closes. Pages opened from a form have a button back to it.
- An empty required field is named beside the form instead of being refused with its key. A form nobody has filled in says "Not set" rather than "In effect".
- A long folder path no longer squeezes its field's name into a column of single letters.
- What you set and save in the Console is in effect at once; there is no separate accept. This covers settings forms, extension registration, LLMs and models, and the operator's file editor. Only the files that save wrote are accepted, exactly as written, and the audit log records it as your accept. It still waits, and shows what changed, when it was saved over a change nobody accepted, when something else wrote the file meanwhile, when the file sets limits (the gate, control packs, filters), when it deserves a second look (such as an operation that cannot be undone), or when the difference cannot be shown whole (such as a program). The page says which of these it was. A save that fails half-way names what it did write. Changes written by an AI or a program wait as before.
- Accept appears once, at the top of the settings, and only while something waits.
- The Console says when its right to act for you ends: the last 30 minutes are counted down, and after that it says it only shows. It used to keep saying it could act and then fail.
- Settings that were begun and are not usable yet are named at the top of every other settings page, with the next step and a button to it. This covers installed forms, and forms whose program a registered panel already runs.
- **Set it all up** does the whole way in one go, when choosing the compartments is all a person has to decide (the desk's form today). It shows what it will do: the roles it adds, the settings it writes and the panels it registers with the program each runs, and then puts it in effect. The roles, settings and panels are checked first, and nothing is written if they do not hold.
- A form that was never filled in and has a newer version asks to be updated first, inside the form.
- Settings that only name where state is kept, with no compartment's entry, are no longer shown as "in effect" and cannot be saved from the form. **Add these entries** adds the missing ones. The desk now says that `ext/desk.toml` has no desk, instead of asking for a folder. Files written another way, such as a single desk at the top level, are not affected.

**Add desk roles** on the compartment page is now offered from the forms on this machine, so it is absent when the desk's form is neither installed nor found beside the Console. Add the roles by hand there, or install the form. The roles it adds no longer pick one AI: they may use what the compartment allows. Narrow them on the same page if needed.

Nothing already accepted changes. The desk's form shows as "Update available" in Settings › Voice & devices; install it to get the new steps. The forms of companion, ops, playground and voice show the same, for a changed description only. A Console older than this change refuses a form that has `roles`, so update `cpt-console` before installing the new form.
