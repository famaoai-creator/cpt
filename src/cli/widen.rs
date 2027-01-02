//! What `cpt autonomy tick` does with labels: takes back what was given for a time and is
//! over, and asks the rules (and their keys) of the widenings that wait.
use crate::*;

/// Take back what is over in every compartment. Before anything else of the tick, and whatever
/// the policy says: a rule gave it, and its time was part of that.
pub(crate) fn lent_tick(root: &Path, state: &Path, now: i64) -> Result<Vec<serde_json::Value>, CptError> {
    let mut out = Vec::new();
    for (id, _) in cpt::run::compartments(root)? {
        match cpt::frame::lent::settle(root, state, id.as_str(), now) {
            Ok(done) => out.extend(done),
            Err(e) => {
                let why = format!("what {id}'s label was given for a time is over and could not be taken back: {}", e.message);
                let day = cpt::clock::date(now);
                let _ = cpt::queue::inform_once(root, state, &id, &format!("label-over:{id}:{day}"), &why, now);
                out.push(json!({ "decision": "label", "compartment": id, "error": why }));
            }
        }
    }
    Ok(out)
}

/// The waiting changes that widen a label inside its frame: each asked of the rule that takes
/// it and its keys, and applied for the rule's time once all said OK.
pub(crate) fn widen_tick(root: &Path, config: &Path, state: &Path, policy: &cpt::autonomy::Policy) -> Result<Vec<serde_json::Value>, CptError> {
    let live = |r: &cpt::autonomy::Effective| r.rule.mode == cpt::autonomy::Mode::Live && r.rule.what.iter().any(|w| w == cpt::autonomy::FRAME_WIDEN);
    if !root.join(ROOT_FILE).is_file() || !policy.rules.iter().any(live) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    loop {
        // One that is applied changes the label the others were written against.
        cpt::proposal::renew(root, state, cpt::clock::now_unix())?;
        let Some(p) = cpt::proposal::widenings(root, config, state)?.into_iter().find(|p| !seen.contains(&p.id)) else { break };
        seen.insert(p.id.clone());
        let subject = cpt::proposal::widen_subject(&p);
        let a = cpt::autonomy::Ask {
            decision: "label",
            compartment: &p.compartment,
            subject: &subject,
            what: cpt::autonomy::FRAME_WIDEN,
            actor: Some("program"),
            ..Default::default()
        };
        let ready = match cpt::autonomy::consider(state, policy, &a, cpt::clock::now_unix())? {
            cpt::autonomy::Considered::Rule(r) if r.mode == cpt::autonomy::Mode::Live => r,
            // No rule, a hold, the shadow: it waits on the person, as it does.
            _ => continue,
        };
        out.push(match widen_one(root, config, state, policy, &ready.rule, &p, &a) {
            Ok(by) => json!({ "decision": "label", "compartment": p.compartment, "proposal": p.id, "by": by }),
            Err(e) => json!({ "decision": "label", "compartment": p.compartment, "proposal": p.id, "not_done": e.message }),
        });
    }
    if !out.is_empty() {
        cpt::queue::sync(root, state, cpt::clock::now_unix())?;
    }
    Ok(out)
}

fn widen_one(
    root: &Path,
    config: &Path,
    state: &Path,
    policy: &cpt::autonomy::Policy,
    rule: &str,
    p: &cpt::proposal::Proposal,
    a: &cpt::autonomy::Ask,
) -> Result<String, CptError> {
    let r = policy.rules.iter().find(|r| r.id == rule).ok_or_else(|| format!("rule {rule} is not in the policy"))?;
    let (Some(keys_in), Some(days)) = (&r.rule.keys_in, r.rule.until_max_days) else {
        return Err(format!("rule {rule} has no keys_in or until_max_days").into());
    };
    let checkers = cpt::CompartmentId::new(keys_in)?;
    apart(root, &checkers, &r.rule.keys, p)?;
    // Keys are agents: two ticks do not have them read at once.
    let _one = cpt::act::keys_lock(state, &checkers)?.ok_or("its keys are deciding something else now: the next tick asks")?;
    let task = cpt::proposal::widen_task(root, p, days)?;
    // Said first: a run that dies while they read leaves it to the person, if the label changes.
    cpt::proposal::keys_asked(root, state, &p.id, true)?;
    let by = match by_rule_keyed("widening a label", a, root, Some((&checkers, task)))? {
        Keyed::Decided(by, _) => by,
        Keyed::Refused(no, person_decides) => {
            cpt::proposal::key_no(root, state, &p.id, &no)?;
            return Err(person_decides.into());
        }
    };
    cpt::proposal::keys_asked(root, state, &p.id, false)?;
    let now = cpt::clock::now_unix();
    let c = cpt::connect::Connections::load(config)?;
    cpt::proposal::apply_widening(root, config, state, p, &by, now + i64::from(days) * 86_400, &|n| c.kind(n).is_some(), now)?;
    Ok(by)
}

/// Whether the keys' compartment is apart from the one whose label changes: it reads nothing of
/// it, its roles reach nothing, and it tells its LLMs nothing the other may not tell them.
fn apart(root: &Path, checkers: &cpt::CompartmentId, keys: &[String], p: &cpt::proposal::Proposal) -> Result<(), CptError> {
    let all = cpt::intake::compartments(root)?;
    let at = |id: &str| all.iter().find(|c| c.id.as_str() == id).ok_or_else(|| CptError::not_found(format!("'{id}' is not an active compartment")));
    let (place, served) = (at(checkers.as_str())?, at(&p.compartment)?);
    let today = cpt::clock::today(root)?;
    if let Some(g) = cpt::agreement::load(root)?.iter().find(|g| g.reader == *checkers && g.owner.as_str() == p.compartment && g.in_force(&today)) {
        return Err(
            format!("the keys' compartment {checkers} reads files of {} (agreement {}): who looks at its settings does not", p.compartment, g.id).into()
        );
    }
    for name in keys {
        let role = place.label.role(name)?;
        let none = |v: &Option<Vec<String>>| v.as_ref().is_some_and(Vec::is_empty);
        if !none(&role.connections) || !none(&role.devices) {
            return Err(format!("key '{name}' needs connections = [] and devices = [] in {checkers}'s label").into());
        }
        if let Some(llm) = role.llms.as_ref().unwrap_or(&place.label.allow).iter().find(|l| !served.label.allow.contains(l)) {
            return Err(format!("key '{name}' may run {llm}, which {} does not allow", p.compartment).into());
        }
    }
    Ok(())
}
