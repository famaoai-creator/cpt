# One way through every settings form, and the roles it needs made on the way

Setting up an extension in the Console could stop at the last step. The desk's form asked for roles the compartment did not have, sent the person to another page without a way back, lost what had been typed, and asked for the same compartment three times (state scope, entry, folder).

Every settings form (`console.form.json`) now goes the same way: install the form, accept it, fill it in and save, accept the settings. The form shows which step is next.

- Adding a compartment's entry fills in a required field that has only one choice, such as its folder, and `[cpt] scopes`. Values already there are not changed.
- A form can say which label roles its program needs (`form.roles`, see the [Console README](../../projects/console/README.md)). When a compartment lacks them, **Make the roles** shows what they may do, and adds them after confirmation. Existing roles are not changed.
- Unsaved input stays while other settings pages are open, until the settings window closes. Pages opened from a form have a button back to it.
- An empty required field is named beside the form instead of being refused with its key. A form nobody has filled in says "Not set" rather than "In effect".
- A long folder path no longer squeezes its field's name into a column of single letters.
- Accept appears once, at the top of the settings.

**Add desk roles** on the compartment page is now offered from the forms on this machine, so it is absent when the desk's form is neither installed nor found beside the Console. Add the roles by hand there, or install the form. The roles it adds no longer pick one AI: they may use what the compartment allows. Narrow them on the same page if needed.

Nothing already accepted changes. The desk's form shows as "Update available" in Settings › Voice & devices; install and accept it to get the new steps. A Console older than this change refuses a form that has `roles`, so update `cpt-console` before installing the new form.
