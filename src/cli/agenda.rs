//! `cpt agenda` and `cpt decisions`.

use crate::*;

pub(crate) fn agenda_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use cpt::agenda::{self, Spec, Window};
    let (verb, rest) = match rest.first().copied() {
        Some(v @ ("add" | "change" | "done" | "reopen" | "cancel" | "accept" | "decline")) => (v, &rest[1..]),
        _ => ("list", rest),
    };
    let mut words: Vec<&str> = Vec::new();
    let mut flags: Vec<(String, String)> = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        if let Some(f) = a.strip_prefix("--") {
            if f == "all" || f == "here" {
                flags.push((f.into(), String::new()));
                continue;
            }
            let v = it.next().ok_or_else(|| format!("--{f} needs a value"))?;
            flags.push((f.into(), (*v).to_owned()));
        } else {
            words.push(a);
        }
    }
    let allowed: &[&str] = match verb {
        "list" => &["compartment", "here", "from", "to", "all"],
        "add" => &["compartment", "title", "at", "end", "kind", "ref", "note"],
        "change" => &["title", "at", "end", "kind", "ref", "note"],
        "accept" => &["title", "at", "end", "kind", "note"],
        _ => &["reason"],
    };
    if let Some((f, _)) = flags.iter().find(|(f, _)| !allowed.contains(&f.as_str())) {
        return Err(format!("cpt agenda {verb} takes no --{f}; {}", usage_of(&["agenda", verb])).into());
    }
    let one = |k: &str| flags.iter().rev().find(|(f, _)| f == k).map(|(_, v)| v.clone());
    let many = |k: &str| -> Option<Vec<String>> {
        let v: Vec<String> = flags.iter().filter(|(f, _)| f == k).map(|(_, v)| v.clone()).collect();
        (!v.is_empty()).then_some(v)
    };
    let root = root_of(None, cwd)?;
    let spec = || Spec { kind: one("kind"), title: one("title"), at: one("at"), end: one("end"), refs: many("ref"), note: one("note") };
    // The person, or a live `agenda` rule for the compartment (a program: Kyberion, a scheduler).
    // A rule never puts an entry with a `capture:` reference (the person's mark that it is
    // recorded) on the agenda; a `record` rule starts from the
    // entry a calendar made instead (see `record_start`): by default only one a person
    // accepted; one this rule accepts only if the record rule says `rule_accepted = true`.
    let by = if verb == "list" {
        caller()
    } else {
        // The entry a change or a cancellation is about, and whether the person marked it for capture.
        let (mut a_capture, mut calendared) = (false, false);
        let compartment = match (verb, words.as_slice()) {
            ("add", []) => one("compartment").ok_or("--compartment is needed")?,
            ("accept" | "decline", [pid]) => cpt::agenda_in::find(&state_dir().ok_or("HOME is not set")?, &root, pid)?.compartment,
            (_, [id]) => {
                let i = agenda::find(&root, id)?;
                a_capture = i.refs.iter().any(|r| r.starts_with("capture:"));
                calendared = i.refs.iter().any(|r| r.starts_with("intake:"));
                i.compartment
            }
            _ => return Err(usage_of(&["agenda", verb])),
        };
        let subject = format!("{compartment}:{}", words.first().copied().unwrap_or("new"));
        let what = format!("agenda {verb}");
        let a = cpt::autonomy::Ask { decision: "agenda", compartment: &compartment, subject: &subject, what: &what, ..Default::default() };
        let (by, rule) = person_or_rule(&format!("cpt agenda {verb}"), &a, env_session, &root, None)?;
        if rule && spec().refs.iter().flatten().any(|r| r.starts_with("capture:")) {
            return Err("a rule does not mark an entry for capture (--ref capture:...): that is the person's; a record rule starts recording from the entry a calendar made".into());
        }
        // What a calendar put on the agenda (and a record rule may record) is the person's
        // to bring back or move: a rule cancels it, never reopens or changes it, and never
        // makes an entry look calendared.
        if rule && spec().refs.iter().flatten().any(|r| r.starts_with("intake:")) {
            return Err("a rule does not give an entry a calendar reference (--ref intake:...): calendar entries come from cpt agenda accept".into());
        }
        if rule && calendared && matches!(verb, "reopen" | "change") {
            return Err(format!("a rule does not {verb} an entry its calendar made (it has an intake: reference): bringing it back or moving it is the person's").into());
        }
        if rule && a_capture {
            return Err(format!("a rule does not {verb} an entry marked for capture (it has a capture: reference): what is recorded is the person's").into());
        }
        by
    };
    let item = |i: agenda::Item| -> Result<ExitCode, CptError> {
        print_json("cpt.agenda-entry/1", &serde_json::to_value(i).map_err(|e| e.to_string())?);
        Ok(ExitCode::SUCCESS)
    };
    match (verb, words.as_slice()) {
        ("list", []) => {
            // An agent's session reads its own compartment's agenda only; outside sessions (the
            // person, the console) every compartment's.
            let in_session = env_session.is_some_and(|s| !s.is_empty()) || under_a_session();
            let own = if in_session { Some(hook::session_for(env_session, cwd)?.ok_or("cpt agenda: a session reads its own compartment's agenda; this one has none")?) } else { None };
            let mut compartments = match (one("compartment"), one("here")) {
                (Some(_), Some(_)) => return Err("cpt agenda: --compartment or --here, not both".into()),
                (Some(c), None) => Some(vec![cpt::label::CompartmentId::new(&c)?]),
                // The compartment of the folder it runs in (a program set up in one compartment's folder).
                (None, Some(_)) => match cpt::locate::locate(cwd, cwd)?.location {
                    cpt::locate::Location::Compartment { label, .. } => Some(vec![label.compartment]),
                    _ => return Err("cpt agenda --here: run it inside a compartment's folder".into()),
                },
                (None, None) => None,
            };
            if let Some(o) = &own {
                if compartments.as_ref().is_some_and(|cs| cs.iter().any(|c| c != o)) {
                    return Err(format!("a session of {o} reads {o}'s agenda only").into());
                }
                compartments = Some(vec![o.clone()]);
            }
            let day = |k: &str, default: i64| -> Result<i64, String> {
                match one(k) {
                    Some(t) => cpt::clock::parse(&t).ok_or(format!("--{k} {t:?}: YYYY-MM-DD, or a time with its zone")),
                    None => Ok(default),
                }
            };
            let now = cpt::clock::now_unix();
            let w = Window { compartments, from: Some(day("from", now - 7 * 86_400)?), to: Some(day("to", now + 90 * 86_400)?), closed: one("all").is_some() };
            let items = agenda::list(&root, None, &w)?;
            // What calendars proposed, waiting on the person.
            let state = state_dir().ok_or("HOME is not set")?;
            let all: Vec<cpt::label::CompartmentId> = cpt::run::compartments(&root)?.into_iter().map(|(c, _)| c).collect();
            let proposals = cpt::agenda_in::waiting(&state, w.compartments.as_deref().unwrap_or(&all))?;
            print_json("cpt.agenda/1", &json!({ "now": cpt::clock::rfc3339(now), "from": w.from.map(cpt::clock::rfc3339), "to": w.to.map(cpt::clock::rfc3339), "items": items, "proposals": proposals }));
            Ok(ExitCode::SUCCESS)
        }
        ("accept", [pid]) => {
            let state = state_dir().ok_or("HOME is not set")?;
            item(cpt::agenda_in::accept(&root, &state, pid, &spec(), &by)?)
        }
        ("decline", [pid]) => {
            let state = state_dir().ok_or("HOME is not set")?;
            let p = cpt::agenda_in::decline(&root, &state, pid, one("reason").as_deref(), &by)?;
            print_json("cpt.agenda-proposal/1", &serde_json::to_value(p).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        ("add", []) => {
            let c = one("compartment").ok_or("--compartment is needed")?;
            let id = agenda::add(&root, &c, &spec(), &by)?;
            item(agenda::list(&root, None, &Window { closed: true, ..Window::default() })?.into_iter().find(|i| i.id == id).ok_or("added, but not found")?)
        }
        ("change", [id]) => item(agenda::change(&root, id, &spec(), &by)?),
        ("done", [id]) => item(agenda::mark(&root, id, "done", one("reason").as_deref(), &by)?),
        ("reopen", [id]) => item(agenda::mark(&root, id, "open", one("reason").as_deref(), &by)?),
        ("cancel", [id]) => item(agenda::mark(&root, id, "cancelled", one("reason").as_deref(), &by)?),
        _ => Err(usage_of(&["agenda", verb])),
    }
}

pub(crate) fn decisions_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use cpt::ledger::{self, Actor, View};
    let session = hook::session_for(env_session, cwd)?;
    let p = cpt::work::place(session.as_ref(), cwd)?;
    let run = std::env::var("CPT_RUN").ok();
    let is_person = person(env_session);
    let by = cpt::work::actor(is_person, run.as_deref());
    let config = config_dir();
    let verb = rest.first().copied().unwrap_or("list");
    // Flags after the positional words; a flag may repeat (--evidence).
    let (words, flags) = {
        let mut words = Vec::new();
        let mut flags: Vec<(String, String)> = Vec::new();
        let mut it = rest.iter().skip(usize::from(!rest.is_empty()));
        while let Some(a) = it.next() {
            if let Some(f) = a.strip_prefix("--") {
                if f == "all" {
                    flags.push(("all".into(), String::new()));
                    continue;
                }
                let v = it.next().ok_or(format!("{a} needs a value"))?;
                flags.push((f.to_owned(), v.to_string()));
            } else {
                words.push(a.to_string());
            }
        }
        (words, flags)
    };
    let one = |k: &str| -> Option<String> {
        flags
            .iter()
            .rev()
            .find(|(f, _)| f == k)
            .map(|(_, v)| v.clone())
    };
    let many = |k: &str| -> Vec<String> {
        flags
            .iter()
            .filter(|(f, _)| f == k)
            .map(|(_, v)| v.clone())
            .collect()
    };
    let need = |k: &str| -> Result<String, String> { one(k).ok_or(format!("--{k} is required")) };
    let allowed: &[&str] = match verb {
        "list" => &["as-of", "known-at", "all"],
        "show" => &["as-of", "known-at"],
        "raise" => &["title", "subject", "ref"],
        "propose" => &["value", "reason"],
        "decide" => &[
            "value",
            "by",
            "role",
            "at",
            "via",
            "evidence",
            "options",
            "supersedes",
            "change",
            "reason",
        ],
        "confirm" => &["at", "evidence", "by", "role", "via"],
        "reopen" | "withdraw" => &["at", "reason"],
        "correct" => &[
            "reason", "title", "value", "by", "role", "at", "via", "evidence",
        ],
        "affected" | "policy" => &[],
        _ => return Err(usage_of(&["decisions", verb])),
    };
    if let Some((f, _)) = flags.iter().find(|(f, _)| !allowed.contains(&f.as_str())) {
        return Err(format!(
            "cpt decisions {verb} takes no --{f}; {}",
            usage_of(&["decisions", verb])
        ).into());
    }
    if ledger::PERSON_ONLY.contains(&match verb {
        "decide" => "decided",
        "confirm" => "confirmed",
        "reopen" => "reopened",
        "withdraw" => "withdrawn",
        "correct" => "corrected",
        _ => "",
    }) {
        people_only(&format!("cpt decisions {verb}"), env_session)?;
    }
    // ledger.toml is one of the operator's files: the person is told when it changed since
    // they accepted it (cpt ext accept); what runs on its own is refused.
    if matches!(verb, "decide" | "confirm" | "correct" | "policy") {
        extensions_ok(cwd, env_session)?;
    }
    let pol = || ledger::policy(config.as_deref(), &p.compartment);
    let time = |k: &str| -> Result<Option<i64>, String> {
        one(k).map(|t| ledger::when(&t).map(|(_, s)| s)).transpose()
    };
    let view = || -> Result<View, String> {
        Ok(View {
            as_of: time("as-of")?,
            known_at: time("known-at")?,
        })
    };
    let evidence = |pol: &ledger::Policy| -> Result<Vec<ledger::Evidence>, String> {
        many("evidence")
            .iter()
            .map(|e| ledger::evidence(&p, pol, e))
            .collect()
    };
    let actor = |k: &str| -> Result<Option<Actor>, String> {
        one(k)
            .map(|a| Actor::parse(&a, one("role").as_deref()))
            .transpose()
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match (verb, words.as_slice()) {
        ("list", w @ ([] | [_])) => {
            let issues = ledger::issues(&p.root, &p.compartment, w.first().copied(), view()?)?;
            let shown: Vec<&ledger::Issue> = issues
                .iter()
                .filter(|i| one("all").is_some() || i.state != "withdrawn")
                .collect();
            let carries: cpt::Origin = shown
                .iter()
                .flat_map(|i| i.carries.iter().cloned())
                .collect();
            ledger::note_read(
                &p.root,
                &p.compartment,
                run.as_deref(),
                "cpt decisions",
                &carries,
            )?;
            print_json(
                "cpt.decisions/1",
                &json!(shown.iter().map(|i| ledger::summary(i)).collect::<Vec<_>>()),
            );
        }
        ("show", [case, issue]) => {
            let issues = ledger::issues(&p.root, &p.compartment, Some(case), view()?)?;
            let i = issues
                .into_iter()
                .find(|i| &i.issue == issue)
                .ok_or(format!("no issue {issue} in case {case} (at that time)"))?;
            ledger::note_read(
                &p.root,
                &p.compartment,
                run.as_deref(),
                "cpt decisions",
                &i.carries,
            )?;
            print_json(
                "cpt.decision-issue/1",
                &serde_json::to_value(&i).map_err(|e| e.to_string())?,
            );
        }
        ("raise", [case]) => {
            let carries = ledger::session_carries(&p.root, &p.compartment, run.as_deref())?;
            let issue = ledger::raise(
                &p,
                case,
                &need("title")?,
                one("subject").as_deref(),
                one("ref").as_deref(),
                &by,
                carries,
            )?;
            print_json(
                "cpt.decision-event/1",
                &json!({ "case": case, "issue": issue, "event": "raised" }),
            );
        }
        ("propose", [case, issue]) => {
            let carries = ledger::session_carries(&p.root, &p.compartment, run.as_deref())?;
            let id = ledger::propose(
                &p,
                case,
                issue,
                ledger::value(&need("value")?)?,
                one("reason").as_deref(),
                &by,
                carries,
            )?;
            print_json(
                "cpt.decision-event/1",
                &json!({ "case": case, "issue": issue, "id": id, "event": "proposed" }),
            );
        }
        ("decide", [case, issue]) => {
            let pol = pol()?;
            let d = ledger::Decide {
                value: ledger::value(&need("value")?)?,
                options: one("options")
                    .map(|o| {
                        serde_json::from_str(&o).map_err(|e| format!("--options is JSON: {e}"))
                    })
                    .transpose()?,
                decided_by: actor("by")?.ok_or(
                    "--by <kind:id> is required: who decided (customer:acme/suzuki, member:taro)",
                )?,
                decided_at: need("at")?,
                via: one("via"),
                evidence: evidence(&pol)?,
                supersedes: one("supersedes"),
                change: one("change"),
                reason: one("reason"),
            };
            let (id, assurance) = ledger::decide(&p, &pol, case, issue, d, &by)?;
            print_json(
                "cpt.decision-event/1",
                &json!({ "case": case, "issue": issue, "id": id, "event": "decided", "assurance": assurance,
                "affected": ledger::affected(&p.root, &p.compartment)? }),
            );
        }
        ("confirm", [case, issue]) => {
            let pol = pol()?;
            let id = ledger::confirm(
                &p,
                &pol,
                case,
                issue,
                actor("by")?,
                &need("at")?,
                one("via").as_deref(),
                evidence(&pol)?,
                &by,
            )?;
            print_json(
                "cpt.decision-event/1",
                &json!({ "case": case, "issue": issue, "id": id, "event": "confirmed" }),
            );
        }
        ("reopen" | "withdraw", [case, issue]) => {
            let kind = if verb == "reopen" {
                "reopened"
            } else {
                "withdrawn"
            };
            let id = ledger::reopen_or_withdraw(
                &p,
                case,
                issue,
                kind,
                &need("at")?,
                &need("reason")?,
                &by,
            )?;
            print_json(
                "cpt.decision-event/1",
                &json!({ "case": case, "issue": issue, "id": id, "event": kind,
                "affected": ledger::affected(&p.root, &p.compartment)? }),
            );
        }
        ("correct", [case, event]) => {
            let pol = pol()?;
            let c = ledger::Correct {
                title: one("title"),
                value: one("value").map(|v| ledger::value(&v)).transpose()?,
                decided_by: actor("by")?,
                decided_at: one("at"),
                via: one("via"),
                evidence: if many("evidence").is_empty() {
                    None
                } else {
                    Some(evidence(&pol)?)
                },
            };
            let id = ledger::correct(&p, &pol, case, event, c, &need("reason")?, &by)?;
            print_json(
                "cpt.decision-event/1",
                &json!({ "case": case, "target": event, "id": id, "event": "corrected",
                "affected": ledger::affected(&p.root, &p.compartment)? }),
            );
        }
        ("affected", []) => print_json(
            "cpt.decisions-affected/1",
            &json!(ledger::affected(&p.root, &p.compartment)?),
        ),
        ("policy", []) => print_json(
            "cpt.decisions-policy/1",
            &serde_json::to_value(pol()?).map_err(|e| e.to_string())?,
        ),
        _ => return Err(usage_of(&["decisions", verb])),
    }
    Ok(ExitCode::SUCCESS)
}
