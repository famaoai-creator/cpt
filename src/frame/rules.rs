//! The frame of a compartment's rules: the most AI may come to decide there without asking.
//!
//! `<config>/controls/rule-frames/<compartment>.toml` is written as the `[[rule]]` tables of
//! `autonomy.toml`, each the widest rule that may be. Like a label's frame it is the person's
//! (nothing under `controls/` is accepted by a rule), counts only as they accepted it, and
//! applies nothing: it is a mark beside a proposal.
//!
//! [`judge`] is the one place where rules are held against it. It looks at every rule that
//! would then decide what the proposed ones do, not at those alone, so that many small rules
//! do not add up past what the frame gives a day or a month.
//!
//! A rule the person took away is asked again, though the frame holds it ([`taken`]).
//!
//! Where it is not plain that a rule is the narrower one, it is not inside.
//!
//! Model: `docs/formal/boundaries/rule_frame.py`.
pub mod taken;

use super::Verdict;
use crate::autonomy::{names_operation, narrower_hours, rule_id, Mode, Policy, Rule};
use crate::spend::Limit;
use std::path::Path;

pub const DIR: &str = "controls/rule-frames";
/// Most rules of one frame: a person reads it whole.
pub const MAX_RULES: usize = 40;

pub fn relative(id: &str) -> String {
    format!("{DIR}/{id}.toml")
}

/// Whether `file` is where a frame of rules is written, and of which compartment.
pub fn compartment_of(file: &str) -> Option<&str> {
    super::named_in(DIR, file)
}

/// `text` is a frame of compartment `id`'s rules.
pub fn check(id: &str, text: &str) -> Result<(), String> {
    parse(id, text).map(|_| ())
}

fn parse(id: &str, text: &str) -> Result<Vec<Rule>, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(default)]
        rule: Vec<Rule>,
    }
    let rules = toml::from_str::<File>(text).map_err(|e| format!("a frame of rules is written as [[rule]] tables: {e}"))?.rule;
    if rules.len() > MAX_RULES {
        return Err(format!("a frame has at most {MAX_RULES} rules"));
    }
    for r in &rules {
        if r.compartment != id {
            return Err(format!("the frame has a rule for compartment {:?}, and its file is {id:?}'s", r.compartment));
        }
        if !crate::autonomy::DELEGABLE.contains(&r.decision.as_str()) {
            return Err(format!("{:?} is no decision a rule takes", r.decision));
        }
        if r.decision == crate::autonomy::RULE {
            return Err("a rule that decides about rules is the person's, in no frame".into());
        }
        if r.until.is_some() {
            return Err("a frame has no until: how long rules inside it stay is the rule's that puts them in effect (until_max_days)".into());
        }
        if let Some(h) = &r.hours {
            crate::autonomy::narrower_hours(h, h)?;
        }
    }
    Ok(rules)
}

/// Hold the rules of `policy` and, added to them, `proposed` against the frame of compartment
/// `id`. `written`: the rules of `autonomy.toml` as they are written (a pack that tightens one
/// may go).
pub fn judge(config: &Path, state: &Path, id: &str, policy: &Policy, written: &[Rule], proposed: &[Rule]) -> Verdict {
    let (sha256, frame) = match super::accepted(config, state, &relative(id), |text| Ok((crate::audit::sha256_hex(text.as_bytes()), parse(id, text)?))) {
        Ok(Some(f)) => f,
        Ok(None) => return Verdict::None,
        Err(why) => return Verdict::Unusable(why),
    };
    if let Some(r) = proposed.iter().find(|r| r.compartment != id) {
        return Verdict::Over(format!("a rule for {}", r.compartment));
    }
    let touched = |d: &str| proposed.iter().any(|r| r.decision == d);
    // What a Cedar rule permits is not comparable field by field.
    if let Some(e) = policy.rules.iter().find(|e| e.bound.is_some() && e.rule.mode == Mode::Live && e.decisions.iter().any(|d| touched(d))) {
        return Verdict::Over(format!("{}, of {}", e.id, e.written_in));
    }
    let there = taken::live(written, id).filter(|r| touched(&r.decision));
    if let Err(what) = inside(&frame, there.chain(proposed)) {
        return Verdict::Over(what);
    }
    match taken::back(state, id, &sha256, written, proposed) {
        Ok(None) => Verdict::Inside,
        Ok(Some(what)) => Verdict::Taken(what),
        Err(why) => Verdict::Unusable(why),
    }
}

/// Which of the rules of `written` that decide for a time in compartment `id`, over or not, is
/// for some of what `proposed` is for. To have more of the same after it is the person's: one
/// rule put in effect before the other ends would otherwise go on for good.
pub fn for_a_time(written: &[Rule], id: &str, proposed: &[Rule]) -> Option<String> {
    taken::live(written, id).find(|w| w.until.is_some() && proposed.iter().any(|p| taken::overlap(w, p))).map(rule_id)
}

/// What is left of a rule of the frame, each rule counted against one that holds it.
struct Left<'a> {
    rule: &'a Rule,
    daily: Option<u32>,
    spend: Option<Limit>,
}

fn inside<'a>(frame: &[Rule], rules: impl Iterator<Item = &'a Rule>) -> Result<(), String> {
    let mut left: Vec<Left> = frame.iter().map(|f| Left { rule: f, daily: f.daily, spend: f.spend.clone() }).collect();
    for r in rules {
        let mut why = None;
        let taken = left.iter_mut().filter(|l| l.rule.decision == r.decision).any(|l| match past(l.rule, r).map_or_else(|| l.take(r), Err) {
            Ok(()) => true,
            Err(what) => {
                why.get_or_insert(what);
                false
            }
        });
        if !taken {
            return Err(format!("{} of {} ({})", why.unwrap_or("the decision"), rule_id(r), r.decision));
        }
    }
    Ok(())
}

impl Left<'_> {
    /// Take `r`'s share of what is counted, or say what there is too little of.
    fn take(&mut self, r: &Rule) -> Result<(), &'static str> {
        let daily = match (self.daily, r.daily) {
            (None, _) => None,
            (Some(left), Some(n)) => Some(left.checked_sub(n).ok_or("daily, with the other rules,")?),
            (Some(_), None) => return Err("daily"),
        };
        if let (Some(left), Some(s)) = (&mut self.spend, &r.spend) {
            let less = |left: i64, n: i64| (n <= left).then(|| left - n).ok_or("spend, with the other rules,");
            let day = match (left.day, s.day) {
                (None, _) => None,
                (Some(l), Some(n)) => Some(less(l, n)?),
                (Some(_), None) => return Err("spend.day"),
            };
            (left.month, left.day) = (less(left.month, s.month)?, day);
        }
        self.daily = daily;
        Ok(())
    }
}

/// What `r` may do that the rule `f` of the frame may not, looking at the two alone. Every
/// field is named here, so that a new one does not compile until it is decided about.
fn past(f: &Rule, r: &Rule) -> Option<&'static str> {
    let Rule {
        proposed_by: _,
        why: _,
        decision,
        compartment: _, // The caller's: a rule for every compartment acts in this one too.
        recipe,
        review_delivered,
        review_waiting,
        source,
        mode,
        advice,
        hours,
        daily: _, // Counted together ([`Left::take`]).
        sample,
        keys,
        keys_in,
        to,
        from,
        keep_days,
        delete_data,
        until_max_days,
        grace_max_days,
        tools,
        irreversible,
        spend,
        files,
        key_record,
        lead_minutes: _, // With the two below, in `record_window`.
        grace_minutes: _,
        overrun_minutes: _,
        rule_accepted,
        adhoc_minutes,
        what,
        until: _, // It only ends the rule sooner.
        only,
    } = r;
    // A list that names nothing takes anything.
    let listed = |f: &[String], r: &[String]| f.is_empty() || (!r.is_empty() && r.iter().all(|x| f.contains(x)));
    let at_most = |f: Option<u32>, r: Option<u32>| f.is_none_or(|m| r.is_some_and(|n| n <= m));
    let (fw, rw) = (f.record_window(), r.record_window());
    let keys_ok = match decision.as_str() {
        // These keys give the answer rather than each having to agree.
        "answer" => keys == &f.keys,
        _ => f.keys.iter().all(|k| keys.contains(k)) && (f.keys.is_empty() || keys_in == &f.keys_in),
    };
    let record_ok = f
        .key_record
        .as_ref()
        .is_none_or(|f| key_record.as_ref().is_some_and(|r| r.settled >= f.settled && r.agreement >= f.agreement && r.false_ok <= f.false_ok));
    let spend_ok = match (&f.spend, spend) {
        (None, None) => true,
        (Some(f), Some(r)) => f.currency == r.currency && r.each <= f.each && r.payees.iter().all(|p| f.payees.contains(p)),
        // One decides writes that spend and the other those that do not.
        _ => false,
    };
    let adhoc_ok = match (f.adhoc_minutes, adhoc_minutes) {
        (None, None) => true,
        (Some(f), Some(r)) => *r <= f,
        _ => false,
    };
    let what_ok = if what.is_empty() {
        f.what.is_empty()
    } else if f.what.is_empty() {
        // Operations a rule takes only by their names are in the frame only by their names.
        what.iter().all(|w| names_operation(decision, None, w))
    } else {
        what.iter().all(|w| f.what.iter().any(|x| x == w || names_operation(decision, Some(x), w)))
    };
    let tool = |t: &String| f.tools.contains(t) || (decision == "act" && !t.contains('*') && crate::connect::reads_tool(&f.tools, t));
    let tools_ok = match (f.tools.is_empty(), tools.is_empty()) {
        // `tools` with none named takes only those pinned by a hash; a named one need not be.
        (true, named_none) => named_none || decision == "act",
        (false, named_none) => !named_none && tools.iter().all(tool),
    };
    [
        ("mode", *mode == Mode::Shadow || f.mode == Mode::Live),
        ("recipe", f.recipe.is_none() || *recipe == f.recipe),
        ("review_delivered", !review_delivered || f.review_delivered),
        ("review_waiting", !review_waiting || f.review_waiting),
        // Naming a source also lets a rule take what has one or others were heard in.
        ("source", *source == f.source),
        ("advice", advice.as_deref() != Some("any") || f.advice.as_deref() == Some("any")),
        ("hours", f.hours.as_deref().is_none_or(|f| hours.as_deref().is_some_and(|r| narrower_hours(f, r) == Ok(true)))),
        ("sample", *sample >= f.sample),
        ("keys", keys_ok),
        ("to", listed(&f.to, to)),
        ("from", listed(&f.from, from)),
        ("keep_days", f.keep_days.is_none_or(|f| keep_days.is_some_and(|r| r >= f))),
        ("delete_data", !delete_data || f.delete_data),
        ("until_max_days", at_most(f.until_max_days, *until_max_days)),
        ("grace_max_days", at_most(f.grace_max_days, *grace_max_days)),
        ("tools", tools_ok),
        ("irreversible", !irreversible || f.irreversible),
        ("spend", spend_ok),
        ("files", *files == f.files),
        ("key_record", record_ok),
        ("the recording's window", rw.0 <= fw.0 && rw.1 <= fw.1 && rw.2 <= fw.2),
        ("rule_accepted", !rule_accepted || f.rule_accepted),
        ("adhoc_minutes", adhoc_ok),
        ("what", what_ok),
        ("only", only.is_none() && f.only.is_none()),
    ]
    .into_iter()
    .find_map(|(field, ok)| (!ok).then_some(field))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(text: &str) -> Vec<Rule> {
        parse("a", &text.replace("R ", "[[rule]]\ncompartment = \"a\"\nmode = \"live\"\n")).unwrap()
    }

    fn held(frame: &str, r: &str) -> Result<(), String> {
        inside(&rules(frame), rules(r).iter())
    }

    #[test]
    fn a_rule_is_inside_only_where_every_field_is_no_wider() {
        let f = "R decision = \"send\"\nto = [\"b\", \"c\"]\ndaily = 10\nhours = \"09:00-18:00\"\nsample = 0.2\nkeys = [\"reader\"]\n";
        let r = |x: &str| format!("R decision = \"send\"\n{x}");
        let base = "to = [\"b\"]\ndaily = 5\nhours = \"10:00-12:00\"\nsample = 0.5\nkeys = [\"reader\", \"second\"]\n";
        assert_eq!(held(f, &r(base)), Ok(()));
        for (from, to, field) in [
            ("to = [\"b\"]", "to = [\"b\", \"d\"]", "to"),
            ("to = [\"b\"]", "", "to"),
            ("daily = 5", "daily = 11", "daily"),
            ("daily = 5", "", "daily"),
            ("hours = \"10:00-12:00\"", "hours = \"17:00-19:00\"", "hours"),
            ("hours = \"10:00-12:00\"", "", "hours"),
            ("sample = 0.5", "", "sample"),
            ("keys = [\"reader\", \"second\"]", "keys = [\"second\"]", "keys"),
            ("sample = 0.5", "sample = 0.5\nwhat = [\"reconcile\"]", "what"),
        ] {
            let why = held(f, &r(&base.replace(from, to))).unwrap_err();
            assert!(why.starts_with(field), "{to:?}: {why}");
        }
        assert!(held(f, "R decision = \"share\"\n").unwrap_err().starts_with("the decision"));
        // A frame that does not say live holds rules in the shadow only.
        assert!(held(&f.replace("R ", "[[rule]]\ncompartment = \"a\"\n"), &r(base)).unwrap_err().starts_with("mode"));
    }

    #[test]
    fn what_is_counted_is_counted_over_all_the_rules() {
        let (f, r) = ("R decision = \"send\"\ndaily = 10\n", "R decision = \"send\"\ndaily = 5\n");
        assert_eq!(held(f, &r.repeat(2)), Ok(()));
        assert!(held(f, &r.repeat(3)).unwrap_err().starts_with("daily, with the other rules,"));
        // Two rules of the frame hold what each alone does not.
        assert_eq!(held(&f.repeat(2), &r.repeat(4)), Ok(()));
        let spend = |each: u32, month: u32, who: &str| {
            format!("R decision = \"act\"\nspend = {{ currency = \"JPY\", each = {each}, month = {month}, payees = [\"{who}\"] }}\n")
        };
        let f = spend(100, 1000, "x");
        assert_eq!(held(&f, &spend(100, 500, "x").repeat(2)), Ok(()));
        for bad in [spend(100, 500, "x").repeat(3), spend(101, 500, "x"), spend(100, 500, "y"), "R decision = \"act\"\n".into()] {
            assert!(held(&f, &bad).unwrap_err().starts_with("spend"), "{bad}");
        }
    }

    #[test]
    fn what_a_name_opens_is_inside_only_by_that_name() {
        for (f, r, ok) in [
            ("", "what = [\"made\"]", false),
            ("what = [\"made\"]", "what = [\"made\"]", true),
            ("what = [\"made\"]", "", false),
            ("tools = [\"post_*\"]", "tools = [\"post_note\"]", true),
            ("tools = [\"post_*\"]", "tools = [\"del_note\"]", false),
            ("", "tools = [\"post_note\"]", true),
            ("", "irreversible = true", false),
        ] {
            assert_eq!(held(&format!("R decision = \"act\"\n{f}\n"), &format!("R decision = \"act\"\n{r}\n")).is_ok(), ok, "{f} / {r}");
        }
        assert!(held("R decision = \"dispatch\"\n", "R decision = \"dispatch\"\nsource = \"a/x\"\n").is_err());
        assert!(held("R decision = \"tools\"\n", "R decision = \"tools\"\ntools = [\"x\"]\n").is_err());
    }

    #[test]
    fn a_frame_is_of_its_own_compartment_and_of_decisions_a_rule_takes() {
        for bad in ["[[rule]]\ndecision = \"send\"\n", "[[rule]]\ncompartment = \"a\"\ndecision = \"policy\"\n", "[[rules]]\n"] {
            assert!(check("a", bad).is_err(), "{bad}");
        }
        assert!(check("a", "").is_ok());
        assert_eq!(compartment_of("controls/rule-frames/a.toml"), Some("a"));
        assert_eq!(compartment_of("controls/frames/a.toml"), None);
    }
}
