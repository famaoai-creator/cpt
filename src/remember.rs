//! The rule a remembered answer derives. When the person answers a decision of their queue,
//! they may say to remember it (`cpt queue answer --remember <scope>`): decisions like this
//! one are the rule's from then on. The scopes, narrow to wide:
//!
//! * `task` — like this one: work of this recipe, writes of this tool of this connection,
//!   items of this intake source sent to this destination.
//! * `connection` — of this channel or connection or intake source, whatever they are.
//! * `always` — of this kind, in this compartment.
//!
//! (`once` — the default — derives nothing.) What a scope means depends on the decision;
//! one a decision has no use for is refused, so the rule written is never wider than the
//! word the person picked.
//!
//! A derived rule is live at once — the person just made this very decision, so there is
//! nothing a shadow would teach them — but it is no stronger than one written by hand:
//! a sample of its decisions still goes to the person afterwards, breakers and holds stop
//! it, a pack may keep it in the shadow, and a write the operator marked irreversible is
//! never derived from at all.
use crate::autonomy::{Mode, Rule};
use serde_json::json;
use std::path::Path;

/// The scope a remembered answer is kept at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Like this one (the narrowest the decision has).
    Task,
    /// Of this channel, connection or intake source.
    Connection,
    /// Of this kind, in this compartment.
    Always,
}

impl Scope {
    pub fn word(self) -> &'static str {
        match self {
            Scope::Task => "task",
            Scope::Connection => "connection",
            Scope::Always => "always",
        }
    }
}

/// `--remember <scope>`: `once` (the default) derives nothing.
pub fn scope(word: &str) -> Result<Option<Scope>, String> {
    match word {
        "once" => Ok(None),
        "task" => Ok(Some(Scope::Task)),
        "connection" => Ok(Some(Scope::Connection)),
        "always" => Ok(Some(Scope::Always)),
        _ => Err(format!("--remember is one of once, task, connection, always; not {word:?}")),
    }
}

/// A rule as the derivation writes it, with what every remembered rule carries: live, and
/// a sample of its decisions still goes to the person afterwards (as the templates' rules
/// do). `cpt autonomy allow` starts from one too, then puts it back in the shadow unless
/// `--live` is given.
pub fn base_for(decision: &str, compartment: &str) -> Rule {
    Rule {
        decision: decision.into(),
        compartment: compartment.into(),
        recipe: None,
        review_delivered: false,
        proposed_by: None,
        why: None,
        review_waiting: false,
        source: None,
        mode: Mode::Live,
        advice: None,
        hours: None,
        daily: None,
        sample: 0.05,
        keys: vec![],
        keys_in: None,
        to: vec![],
        from: vec![],
        keep_days: None,
        delete_data: false,
        until_max_days: None,
        grace_max_days: None,
        tools: vec![],
        irreversible: false,
        spend: None,
        files: vec![],
        key_record: None,
        lead_minutes: None,
        grace_minutes: None,
        overrun_minutes: None,
        rule_accepted: false,
        adhoc_minutes: None,
        what: vec![],
        until: None,
        only: None,
    }
}

/// The rule answering question `q` with `word` delegates, remembered at `scope`. The
/// question must be a decision the queue waits on, the word one of its options, and the
/// decision one a rule can be derived from (accept, send, act, dispatch); everything else
/// is an error that says why, made before anything is answered.
pub fn rule_for(root: &Path, config: &Path, q: &crate::queue::Question, word: &str, scope: Scope) -> Result<Rule, String> {
    if q.kind != crate::queue::Kind::Decide {
        return Err("--remember derives a rule from a decision (accept, send, act, dispatch), not from a question or a note".into());
    }
    if !q.options.iter().any(|o| o == word) {
        return Err(format!("{word:?} is not an option of this question ({})", q.options.join(", ")));
    }
    let c = q.compartment.as_str();
    match q.subject.split(':').next().unwrap_or_default() {
        "work" => {
            if word != "accept" {
                return Err(format!(
                    "--remember derives a rule only from accepting, not from {word:?}: a work sent back is the agent's to redo, and there is nothing to repeat"
                ));
            }
            let wid = q.subject.splitn(3, ':').nth(2).ok_or("bad subject")?;
            let place = crate::work::place(
                Some(&q.compartment),
                &crate::intake::compartments(root)?.into_iter().find(|x| x.id == q.compartment).ok_or("not active")?.dir,
            )?;
            let w = crate::work::show(&place, wid)?;
            let recipe = w
                .from
                .as_ref()
                .and_then(|f| f.recipe.split('@').next())
                .ok_or("only work of a recipe is delegated: this one was opened by hand, so there is nothing to derive from")?;
            let verdict = w.advice.as_ref().and_then(|a| a["verdict"].as_str());
            acceptance_rule(c, recipe, verdict, scope)
        }
        "send" => {
            if word != "send" {
                return Err(format!("--remember derives a rule only from sending, not from {word:?}"));
            }
            let eid = q.subject.rsplit(':').next().unwrap_or_default();
            let (_, e) = crate::channel::load_envelope(root, &q.compartment, eid)?;
            let mut r = base_for("send", c);
            match scope {
                Scope::Task => return Err("a send rule narrows by the channel it may send on: remember it as connection or always".into()),
                Scope::Connection => r.to = vec![e.channel.clone()],
                Scope::Always => {}
            }
            Ok(r)
        }
        "act" => {
            if word != "deliver" {
                return Err(format!("--remember derives a rule only from delivering, not from {word:?}"));
            }
            let aid = q.subject.rsplit(':').next().unwrap_or_default();
            let e = crate::act::load(root, &q.compartment, aid)?;
            if e.effect == crate::act::Effect::Irreversible {
                return Err(format!(
                    "{} is irreversible: no rule is derived from it (one written by hand takes irreversible writes only with irreversible = true)",
                    e.tool
                ));
            }
            if crate::act::terms(config, &e)?.is_some() {
                return Err(format!("{} spends: a rule for it is written by hand, with its limits (spend = {{ ... }})", e.tool));
            }
            let mut r = base_for("act", c);
            match scope {
                Scope::Task => {
                    r.to = vec![e.connection.clone()];
                    r.tools = vec![e.tool.clone()];
                }
                Scope::Connection => r.to = vec![e.connection.clone()],
                Scope::Always => {}
            }
            Ok(r)
        }
        "dispatch" => {
            if word == "keep" {
                return Err("--remember derives a rule only from dispatching, not from keeping: keeping an item decides nothing about the next one".into());
            }
            let item = q.subject.strip_prefix("dispatch:").unwrap_or_default();
            let mut parts = item.splitn(3, '/');
            let (Some(ic), Some(source)) = (parts.next(), parts.next()) else {
                return Err(format!("{}: not an intake item to derive from", q.subject));
            };
            if ic != c {
                return Err(format!("{}: not of this compartment", q.subject));
            }
            let mut r = base_for("dispatch", c);
            match scope {
                Scope::Task => {
                    r.source = Some(format!("{ic}/{source}"));
                    r.what = vec![word.to_owned()];
                }
                Scope::Connection => r.source = Some(format!("{ic}/{source}")),
                Scope::Always => {}
            }
            Ok(r)
        }
        _ => Err(format!(
            "--remember derives a rule from accepting work, sending a message, delivering a write or dispatching an item; {} is not one of them",
            q.subject.split(':').next().unwrap_or_default()
        )),
    }
}

fn acceptance_rule(c: &str, recipe: &str, verdict: Option<&str>, scope: Scope) -> Result<Rule, String> {
    if verdict == Some("concerns") {
        return Err("the reviewer had concerns about this one: accepting despite them is a judgment, not a rule".into());
    }
    let mut r = base_for("accept", c);
    // Remembering a one-off exception never waives future reviews.
    // The default accept matcher requires an explicit OK.
    match scope {
        Scope::Task => r.recipe = Some(recipe.to_owned()),
        Scope::Connection => return Err("work is not of a connection: remember it as task (this recipe) or always".into()),
        Scope::Always => {}
    }
    Ok(r)
}

/// What the derived rule decides, in one line for the person: which decisions of which
/// compartment it takes from now on.
pub fn summary(rule: &Rule) -> String {
    let mut narrow = Vec::new();
    if rule.decision == "accept" && rule.advice.as_deref() != Some("any") {
        narrow.push("reviewed ok".to_owned());
    }
    if let Some(r) = &rule.recipe {
        narrow.push(format!("of recipe {r}"));
    }
    if !rule.to.is_empty() {
        narrow.push(format!("to {}", rule.to.join(", ")));
    }
    if !rule.tools.is_empty() {
        narrow.push(format!("with tool {}", rule.tools.join(", ")));
    }
    if let Some(s) = &rule.source {
        narrow.push(format!("from {s}"));
    }
    if !rule.what.is_empty() {
        narrow.push(format!("as {}", rule.what.join(", ")));
    }
    let narrow = if narrow.is_empty() { String::new() } else { format!(" ({})", narrow.join(", ")) };
    format!("{} in {}{}", rule.decision, rule.compartment, narrow)
}

/// The `remember` row of the answer's output: what was written, or why not.
pub fn reported(rule: &Rule, scope: Scope, written: Result<serde_json::Value, crate::CptError>) -> serde_json::Value {
    match written {
        Ok(mut w) => {
            w["scope"] = json!(scope.word());
            w["summary"] = json!(summary(rule));
            w
        }
        Err(e) => json!({ "error": format!("the answer stands, but remembering failed: {e}"), "scope": scope.word(), "summary": summary(rule) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::label::CompartmentId;
    use crate::queue::{Kind, Said, State};
    use std::path::PathBuf;

    #[test]
    fn remembering_an_exception_still_requires_future_review() {
        for verdict in [None, Some("none"), Some("ok")] {
            for scope in [Scope::Task, Scope::Always] {
                let rule = acceptance_rule("company-b", "draft", verdict, scope).unwrap();
                assert!(rule.advice.is_none());
                assert!(summary(&rule).contains("reviewed ok"));
            }
        }
        assert!(acceptance_rule("company-b", "draft", Some("concerns"), Scope::Always).is_err());
    }

    fn decide(subject: &str, decision: &str, options: &[&str]) -> crate::queue::Question {
        crate::queue::Question {
            tree: None,
            target_sha256: None,
            answer_attempt: None,
            id: "q-1".into(),
            compartment: CompartmentId::new("company-b").unwrap(),
            kind: Kind::Decide,
            decision: decision.into(),
            subject: subject.into(),
            title: Said::Own("t".into()),
            options: options.iter().map(|o| (*o).to_owned()).collect(),
            created: 0,
            from: "cpt".into(),
            state: State::Open,
            answer: None,
            posted: Vec::new(),
            carries: false,
            reminded: None,
            person_only: false,
            decides: None,
        }
    }

    #[test]
    fn a_dispatch_remembered_narrows_by_source_and_destination() {
        let root = PathBuf::new();
        let q = decide("dispatch:company-b/from-me/m-1", "dispatch", &["company-c", "keep"]);
        let r = rule_for(&root, &root, &q, "company-c", Scope::Task).unwrap();
        assert_eq!(r.decision, "dispatch");
        assert_eq!(r.compartment, "company-b");
        assert_eq!(r.source.as_deref(), Some("company-b/from-me"));
        assert_eq!(r.what, vec!["company-c".to_owned()]);
        assert_eq!(r.mode, Mode::Live);
        assert_eq!(r.sample, 0.05);
        // Connection: the source, wherever its items go.
        let r = rule_for(&root, &root, &q, "company-c", Scope::Connection).unwrap();
        assert_eq!(r.source.as_deref(), Some("company-b/from-me"));
        assert!(r.what.is_empty());
        // Always: any dispatch of the compartment.
        let r = rule_for(&root, &root, &q, "company-c", Scope::Always).unwrap();
        assert!(r.source.is_none() && r.what.is_empty());
    }

    #[test]
    fn keeping_an_item_is_not_a_rule() {
        let root = PathBuf::new();
        let q = decide("dispatch:company-b/from-me/m-1", "dispatch", &["company-c", "keep"]);
        let e = rule_for(&root, &root, &q, "keep", Scope::Task).unwrap_err();
        assert!(e.contains("keeping"), "{e}");
    }

    #[test]
    fn a_word_the_question_does_not_offer_is_not_a_rule() {
        let root = PathBuf::new();
        let q = decide("dispatch:company-b/from-me/m-1", "dispatch", &["company-c", "keep"]);
        assert!(rule_for(&root, &root, &q, "company-d", Scope::Task).unwrap_err().contains("not an option"));
        // Nor is anything derived from a session's question or a note.
        let mut q = decide("act:company-b:a1", "act", &["deliver"]);
        q.kind = Kind::Answer;
        assert!(rule_for(&root, &root, &q, "deliver", Scope::Task).unwrap_err().contains("not from a question"));
        // Nor from a decision of another kind.
        let q = decide("filter:company-b:abc", "filter", &["pass", "keep"]);
        assert!(rule_for(&root, &root, &q, "pass", Scope::Always).unwrap_err().contains("filter"));
    }
}
