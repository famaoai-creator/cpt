// An example control pack in Cedar: copy it to <config>/controls/fsa.cedar (beside the template's fsa.toml) and name
// "fsa" in autonomy.toml's packs (cpt autonomy init --template fsa does). Forbid policies only: cpt permits, these take
// away. Check them with `cpt autonomy verify`; the schema is `cpt autonomy schema pack`.
//
// A starting point, not a legal mapping: check each policy against the guidance your
// compartments follow and say in @reason which part it serves.

@id("no-new-or-close")
@reason("opening and closing a compartment stays with the accountable person")
forbid (principal, action in [Cpt::Action::"new", Cpt::Action::"close"], resource);

@id("disclosure-two-keys")
@reason("a disclosure needs two independent readers (keys)")
forbid (principal, action in [Cpt::Action::"share", Cpt::Action::"release"], resource)
unless { context.keys_named >= 2 };

@id("accept-needs-ok")
@reason("an accept needs the reviewer's OK")
forbid (principal, action == Cpt::Action::"accept", resource)
unless { context has advice && context.advice == "ok" };

@id("office-hours")
@then("shadow")
@reason("outside 08:00-20:00 and at weekends rules only record; the person decides")
forbid (principal, action, resource)
when { context.minute < 480 || context.minute >= 1200 || context.weekday == 0 || context.weekday == 6 };

@id("prove-in-the-shadow")
@then("shadow")
@reason("a rule goes live after 20 shadow decisions in a row the person agreed with")
forbid (principal, action, resource)
when { context.mode == "live" && context.agreed_in_a_row < 20 };

@id("keep-the-log")
@reason("the audit log is kept at least 10 years (placeholder: set your retention duty)")
forbid (principal, action == Cpt::Action::"prune", resource)
unless { context has age_days && context.age_days >= 3650 };
