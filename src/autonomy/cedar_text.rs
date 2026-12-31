//! A folded rule written as Cedar text (for `cpt autonomy show` and the analysis).

use super::zone::parse_hours;
use super::*;

fn cedar_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn cedar_list(v: &[String]) -> String {
    format!("[{}]", v.iter().map(|x| cedar_str(x)).collect::<Vec<_>>().join(", "))
}

fn minutes_of(h: &str) -> Option<(u32, u32)> {
    parse_hours(h).ok()
}

/// What cpt decided of a rule, as a Cedar condition: its id, mode, keys and sample (and,
/// for an analysis, its daily cap and hours, which cpt checks itself at run time).
pub fn binding(e: &Effective, for_analysis: bool) -> String {
    let mut c = vec![
        format!("context.rule == {}", cedar_str(&e.id)),
        format!("context.mode == {}", cedar_str(if e.rule.mode == Mode::Live { "live" } else { "shadow" })),
        format!("context.keys_named == {}", e.rule.keys.len()),
        format!("context.sample_permille == {}", (e.rule.sample * 1000.0).round() as i64),
    ];
    if e.covers("act") {
        c.push(match &e.rule.spend {
            None => "!(context has spend)".into(),
            Some(s) => format!(
                "(context has spend && context.spend.currency == {} && context.spend.amount <= {} && {}.containsAll(context.spend.to))",
                cedar_str(&s.currency),
                s.each,
                cedar_list(&s.payees)
            ),
        });
    }
    if for_analysis {
        if let Some(d) = e.rule.daily {
            c.push(format!("context.decided_today < {d}"));
        }
        for w in &e.windows {
            if let Some((a, b)) = minutes_of(w) {
                c.push(if a < b {
                    format!("(context.minute >= {a} && context.minute < {b})")
                } else {
                    format!("(context.minute >= {a} || context.minute < {b})")
                });
            }
        }
    }
    c.join(" && ")
}

/// A rule as one Cedar permit, as it runs: a Cedar rule's own permit, or a TOML rule
/// written the same way. What `cpt autonomy show` prints and what an analysis reads.
pub fn as_cedar(e: &Effective) -> String {
    if let Some(b) = &e.bound {
        // The run-time permit, plus what cpt checks outside it.
        return crate::cedar::bind(&b.text, &binding(e, true));
    }
    let r = &e.rule;
    let resource = if r.compartment == "*" { "resource".to_owned() } else { format!("resource == Cpt::Compartment::{}", cedar_str(&r.compartment)) };
    let mut c = vec![binding(e, true)];
    if let Some(x) = &r.recipe {
        c.push(format!("(context has recipe && context.recipe == {})", cedar_str(x)));
    }
    if let Some(x) = &r.source {
        c.push(format!("(context has source && context.source == {})", cedar_str(x)));
    }
    match (r.decision.as_str(), r.advice.as_deref()) {
        ("accept", Some("any")) => {}
        ("accept", _) => c.push("(context has advice && context.advice == \"ok\")".into()),
        ("rework", _) => c.push("(context has advice && context.advice == \"concerns\")".into()),
        _ => {}
    }
    if !r.to.is_empty() {
        c.push(format!("(context has to && {}.contains(context.to))", cedar_list(&r.to)));
    }
    if !r.from.is_empty() {
        c.push(format!("{}.containsAll(context.owners)", cedar_list(&r.from)));
    }
    if !r.delete_data {
        c.push("!context.delete_data".into());
    } else {
        if e.requires_handover.is_some() {
            c.push("(!context.delete_data || context.handed_over)".into());
        }
        if e.requires_backup.is_some() {
            c.push("(!context.delete_data || context.backed_up)".into());
        }
    }
    if e.requires_owner_consent.is_some() {
        c.push("(context has owner_consent && context.owner_consent)".into());
    }
    if let Some(k) = r.keep_days {
        c.push(format!("(context has age_days && context.age_days >= {k})"));
    }
    if !r.tools.is_empty() {
        c.push(format!("(context has tool && {}.contains(context.tool))", cedar_list(&r.tools)));
    }
    if !r.files.is_empty() {
        let one = |f: &String| match f.strip_suffix('/') {
            Some(dir) => format!("context.subject like {}", cedar_str(&format!("{dir}/*"))),
            None => format!("context.subject == {}", cedar_str(f)),
        };
        c.push(format!("({})", r.files.iter().map(one).collect::<Vec<_>>().join(" || ")));
    }
    format!("@id({}) permit (principal, action == Cpt::Action::{}, {resource})\nwhen {{ {} }};", cedar_str(&e.id), cedar_str(&r.decision), c.join(" && "))
}
