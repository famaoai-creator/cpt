//! `cpt process`, `cpt matter`, `cpt judgment`, `cpt filter`, `cpt kit`, `cpt act` and `cpt fact`, and their ticks.

use crate::*;

/// `--name value` flags and plain words of a command's arguments.
pub(crate) fn flags_of<'a>(args: &[&'a str], allowed: &[&str], what: &str) -> Result<(Vec<&'a str>, std::collections::BTreeMap<String, String>), CptError> {
    let mut words = Vec::new();
    let mut flags = std::collections::BTreeMap::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(f) = a.strip_prefix("--") {
            if !allowed.contains(&f) {
                return Err(format!("{what} takes no --{f}").into());
            }
            let v = it.next().ok_or_else(|| format!("--{f} needs a value"))?;
            flags.insert(f.to_owned(), (*v).to_owned());
        } else {
            words.push(*a);
        }
    }
    Ok((words, flags))
}

/// `<c>/<id>`: a compartment and a matter of it.
pub(crate) fn matter_ref(s: &str, root: &Path) -> Result<(cpt::intake::Compartment, String), CptError> {
    let (c, m) = s.split_once('/').ok_or_else(|| format!("{s:?}: write <compartment>/<matter>"))?;
    let c = cpt::intake::compartments(root)?
        .into_iter()
        .find(|x| x.id.as_str() == c)
        .ok_or_else(|| CptError::not_found(format!("'{c}' is not an active compartment")))?;
    Ok((c, m.to_owned()))
}

/// A matter whose cause is recorded and that waits only for a free place, in words.
fn place_words(p: &cpt::matter::Place) -> String {
    let list = |v: &[String]| if v.is_empty() { "none".to_owned() } else { v.join(", ") };
    format!("a free place in state {} (key {}, {} at once): taken by {}; waiting longer: {}", p.state, p.key, p.slots, list(&p.taken_by), list(&p.ahead))
}

/// `cpt process check | list`.
pub(crate) fn process_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt process", env_session)?;
    match args {
        ["check", rest @ ..] => {
            let (words, flags) = flags_of(rest, &["compartment"], "cpt process check")?;
            let [file] = words[..] else { return Err(usage_of(&["process", "check"])) };
            let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            let recipes = match flags.get("compartment") {
                Some(c) => {
                    let root = root_of(None, cwd)?;
                    let c = cpt::intake::compartments(&root)?
                        .into_iter()
                        .find(|x| x.id.as_str() == c)
                        .ok_or_else(|| CptError::not_found(format!("'{c}' is not an active compartment")))?;
                    Some(c.label.recipe.keys().cloned().collect())
                }
                None => None,
            };
            let r = cpt::process::check(&text, recipes.as_ref())?;
            let ok = r.ok;
            print_json("cpt.process-check/1", &json!(r));
            Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["replay", rest @ ..] => {
            let (words, flags) = flags_of(rest, &["compartment"], "cpt process replay")?;
            let [file] = words[..] else { return Err(usage_of(&["process", "replay"])) };
            let c = flags.get("compartment").ok_or("cpt process replay <file> --compartment <c>")?;
            let root = root_of(None, cwd)?;
            let compartment = cpt::intake::compartments(&root)?
                .into_iter()
                .find(|x| x.id.as_str() == c)
                .ok_or_else(|| CptError::not_found(format!("'{c}' is not an active compartment")))?;
            let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            let r = cpt::process::check(&text, Some(&compartment.label.recipe.keys().cloned().collect()))?;
            if !r.ok {
                print_json("cpt.process-check/1", &json!(r));
                return Ok(ExitCode::from(1));
            }
            let cand = cpt::process::Process::parse(&text)?;
            let matters = cpt::matter::replay(&root, &compartment.id, &cand)?;
            let same = matters.iter().all(|m| m["same"] == true);
            print_json("cpt.process-replay/1", &json!({ "process": cand.name, "version": cand.version, "sha256": r.sha256, "same": same, "matters": matters }));
            Ok(if same { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["list"] | [] => {
            let root = root_of(None, cwd)?;
            let config = config_folder()?;
            let mut out = Vec::new();
            for (dir, e) in cpt::intake::broken_labels(&root) {
                out.push(json!({ "compartment": dir, "label_error": e, "ok": false, "error": "a label that parses" }));
            }
            for c in cpt::intake::compartments(&root)? {
                for (name, u) in &c.label.process {
                    let r = cpt::matter::declaration(&config, &c, name);
                    out.push(json!({ "compartment": c.id.as_str(), "process": name, "file": u.path(&config), "sha256": u.sha256,
                                     "version": r.as_ref().ok().map(|(p, _)| p.version), "ok": r.is_ok(), "error": r.err() }));
                }
            }
            print_json("cpt.process-list/1", &json!(out));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["process"])),
    }
}

/// `cpt matter list | show | preview | tick | move | abandon`.
pub(crate) fn matter_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt matter", env_session)?;
    let root = root_of(None, cwd)?;
    let config = config_folder()?;
    let state = state_folder()?;
    match args {
        ["list", rest @ ..] | rest @ [] => {
            let (_, flags) = flags_of(rest, &["compartment"], "cpt matter list")?;
            let mut out = Vec::new();
            use cpt::matter::{Wait, WriteIndex};
            let waiting_acts = cpt::act::pending(&root, &state)?;
            let unsettled_acts = cpt::act::unsettled(&root, &state)?;
            let mut writes = WriteIndex::default();
            for (e, _) in &waiting_acts {
                if let Some(id) = &e.matter {
                    writes.pending(e.compartment.as_str(), id, &e.id);
                }
            }
            for (e, _) in &unsettled_acts {
                if let Some(id) = &e.matter {
                    writes.unsettled(e.compartment.as_str(), id, &e.id, e.matter_state.as_deref(), e.matter_entry);
                }
            }
            for c in cpt::intake::compartments(&root)? {
                if flags.get("compartment").is_some_and(|x| x != c.id.as_str()) {
                    continue;
                }
                for m in cpt::matter::load(&root, &c.id)?.into_values() {
                    let held = cpt::autonomy::held(&state, &cpt::matter::scopes(&c.id, &m.process, &m.id))?.map(|h| h.scope);
                    let (acts, reason) = writes.waiting(&m, held.as_deref());
                    // Its cause recorded, only a place missing: say so, not that it waits for one.
                    let place = match reason {
                        Wait::Cause | Wait::Work(_) => cpt::matter::waits_for_place(&root, &config, &state, &c, &m).ok().flatten(),
                        _ => None,
                    };
                    let waits_for = match reason {
                        _ if place.is_some() => place.as_ref().map(place_words).unwrap_or_default(),
                        Wait::Settle(unknown) => format!(
                            "someone to say whether write {} was made, no answer to it was recorded (cpt act settle <write> {}|{} --reason <text>){}",
                            unknown.join(", "),
                            cpt::act::MADE,
                            cpt::act::NOT_MADE,
                            held.as_ref().map(|h| format!("; then held ({h}): cpt unhold {h}")).unwrap_or_default()
                        ),
                        Wait::Held(h) => format!("held ({h}): cpt unhold {h}"),
                        Wait::Decision => format!("a decision on write {} (cpt queue)", acts.join(", ")),
                        Wait::Work(w) => format!("work {w}"),
                        Wait::Cause => "a recorded cause for one of its edges (cpt matter show)".to_owned(),
                        Wait::None => String::new(),
                    };
                    out.push(json!({ "matter": format!("{}/{}", c.id, m.id), "process": m.process, "version": m.version, "state": m.state,
                                     "status": m.status, "since": m.entered_at, "work": m.work, "held": held, "waits_for": waits_for,
                                     "waits_for_place": place, "acts_waiting": acts, "vars": m.vars }));
                }
            }
            print_json("cpt.matter-list/1", &json!(out));
            Ok(ExitCode::SUCCESS)
        }
        ["show", r] => {
            let (c, id) = matter_ref(r, &root)?;
            let m = cpt::matter::load(&root, &c.id)?.remove(&id).ok_or_else(|| CptError::not_found(format!("no matter {r}")))?;
            let held = cpt::autonomy::held(&state, &cpt::matter::scopes(&c.id, &m.process, &m.id))?;
            let place = cpt::matter::waits_for_place(&root, &config, &state, &c, &m).ok().flatten();
            let mut v = json!(m);
            v["held"] = json!(held.map(|h| json!({ "scope": h.scope, "reason": h.reason })));
            v["waits_for_place"] = json!(place);
            print_json("cpt.matter/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["preview"] | ["preview", "--shadow"] => {
            let preview = if args.len() == 1 { cpt::matter::preview } else { cpt::matter::preview_shadow };
            print_json("cpt.matter-preview/1", &json!({ "items": preview(&root, &config, &state)? }));
            Ok(ExitCode::SUCCESS)
        }
        ["tick"] => {
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            // The writes a live rule takes once its keys said OK are decided here too, as in
            // cpt autonomy tick (before the matters: their answers move them in this round).
            // What it did is in the audit log, and why one still waits in cpt act list and the
            // queue; a failure does not stop the tick.
            match acts_tick(&root, &config, &state, &accepted) {
                Ok(acts) => {
                    for a in acts.as_array().into_iter().flatten().filter(|a| a["by"].is_string()) {
                        cpt::diag::note("matter.write", format!("write {} made by {}: {}", a["act"], a["by"], a["outcome"]));
                    }
                }
                Err(e) => cpt::diag::warn("matter.write", format!("the waiting writes were not decided: {e}")),
            }
            let v = cpt::matter::tick(&root, &config, &state, cpt::clock::now_unix(), &accepted)?;
            let failed = v.as_array().is_some_and(|a| a.iter().any(|x| x.get("error").is_some() || x["errors"].as_array().is_some_and(|e| !e.is_empty())));
            print_json("cpt.matter-tick/1", &v);
            Ok(if failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["move", r, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["to", "reason"], "cpt matter move")?;
            let to = flags.get("to").ok_or("say where: --to <state>")?;
            let (c, id) = matter_ref(r, &root)?;
            // The state it enters may ask for a write at once.
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            // Along an edge for a person: the person, or a move rule (what: the states).
            let subject = format!("{}:{id}", c.id);
            let a = cpt::autonomy::Ask { decision: "move", compartment: c.id.as_str(), subject: &subject, what: to, ..Default::default() };
            let (by, _) = person_or_rule("cpt matter move", &a, env_session, &root, None)?;
            cpt::matter::person_move(&root, &config, &state, &c, &id, to, flags.get("reason").map(String::as_str).unwrap_or(""), &by, &accepted)?;
            print_json("cpt.matter-move/1", &json!({ "matter": r, "to": to, "by": by }));
            Ok(ExitCode::SUCCESS)
        }
        ["abandon", r, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["reason"], "cpt matter abandon")?;
            let (c, id) = matter_ref(r, &root)?;
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            cpt::matter::abandon(&root, &state, &c.id, &id, flags.get("reason").map(String::as_str).unwrap_or(""), &by)?;
            print_json("cpt.matter-abandon/1", &json!({ "matter": r, "by": by }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["matter"])),
    }
}

/// The waiting writes a live rule decides (its keys read the action first), made now.
pub(crate) fn acts_tick(root: &Path, config: &Path, state: &Path, accepted: &cpt::ext::Accepted) -> Result<serde_json::Value, CptError> {
    let scan = cpt::run::CompartmentScan::scan(root)?;
    acts_tick_in(root, config, state, accepted, &scan)
}

/// [`acts_tick`], using the compartment folders of a walk the caller already made. A write
/// is read again before it is decided or made.
pub(crate) fn acts_tick_in(
    root: &Path,
    config: &Path,
    state: &Path,
    accepted: &cpt::ext::Accepted,
    scan: &cpt::run::CompartmentScan,
) -> Result<serde_json::Value, CptError> {
    let mut out = Vec::new();
    for (e, f) in cpt::act::pending_in(state, scan)? {
        // The scan is only a way to find folders. Before a key is turned or a decision is
        // recorded for an envelope, establish that its folder is still that compartment.
        if let Err(why) = cpt::intake::compartment_from_scan(scan, &e.compartment) {
            out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why }));
            continue;
        }
        // A write its matter has left behind (ended, or left the state's stay that asked for
        // it) is closed by cpt: no rule is asked (that would count toward its `daily`), no key
        // turned, and the person is not asked about it any more.
        match cpt::act::close_if_left(root, state, &e, cpt::clock::now_unix()) {
            Ok(Some(why)) => {
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "closed": why }));
                continue;
            }
            Ok(None) => {}
            Err(why) => {
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why.message }));
                continue;
            }
        }
        if f.shadowed {
            continue;
        }
        // Not made while the matter cannot have it now (held, or no longer one of its actions).
        let mctx = match e.matter.as_deref().map(|m| cpt::act::still_asked_in(root, config, state, &e, m, scan)).transpose() {
            Ok(m) => m,
            Err(why) => {
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why.message }));
                continue;
            }
        };
        let subject = format!("{}:{}", e.compartment, e.id);
        // What a filter holds is the person's: no rule is asked, no key turned.
        if let Some(why) = cpt::filter::person_only_any(&cpt::act::filtered_now(state, &e)) {
            out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why }));
            continue;
        }
        let spend = match cpt::act::terms(config, &e) {
            Ok(s) => s,
            Err(why) => {
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why }));
                continue;
            }
        };
        let a = cpt::act::ask(&e, &subject, mctx.as_ref(), cpt::act::flags_now(state, &e), spend);
        // Keys are agents: one decision at a time per compartment, whichever tick (or program)
        // asks. The other leaves the write for its next round.
        let Some(_deciding) = cpt::act::keys_lock(state, &e.compartment)? else {
            out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": "another tick is deciding a write of this compartment" }));
            continue;
        };
        // Another tick may have decided it while this one waited for the list.
        if cpt::act::fates(state, &e.compartment)?.get(&e.id).is_none_or(|f| f.status != cpt::act::Status::Pending) {
            continue;
        }
        // The keys judge with what the person said and answered about the matter's works.
        let task = match cpt::act::key_task(root, state, &e) {
            Ok(t) => t,
            Err(why) => {
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why }));
                continue;
            }
        };
        match by_rule_keyed("act", &a, root, Some((&e.compartment, task))) {
            Ok(Keyed::Decided(by, _)) => {
                let r = cpt::act::deliver_in(root, config, state, &e.compartment, &e.id, &by, cpt::clock::now_unix(), accepted, scan);
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "by": by, "outcome": cpt::act::outcome_of(&r) }));
            }
            // A key said no. Where the matter's process names where that goes, the write ends
            // so and the matter is told; else it waits for the person, as it always did.
            Ok(Keyed::Refused(no, person_decides)) => {
                let goes = |m: &cpt::act::MatterCtx| cpt::matter::refusal_goes_in(config, &e.compartment, &m.process, &m.state, &e.action(), scan);
                let goes = mctx.as_ref().is_some_and(|m| goes(m).unwrap_or(false));
                let act = format!("{}/{}", e.compartment, e.id);
                let waits = match goes.then(|| cpt::act::refuse_in(root, config, state, &e.compartment, &e.id, &no, cpt::clock::now_unix(), scan)) {
                    Some(Ok(())) => {
                        out.push(json!({ "act": act, "by": format!("policy:{}", no.rule), "key": no.key, "outcome": cpt::act::REFUSED }));
                        continue;
                    }
                    Some(Err(why)) => format!("{person_decides}; its refusal was not recorded: {}", why.message),
                    None => person_decides,
                };
                // The queue and cpt act list say why it still waits: the person's now.
                let _ = cpt::act::note_wait(state, &e.compartment, &e.id, &waits);
                out.push(json!({ "act": act, "not_done": waits }));
            }
            Err(why) => {
                if why.message.contains("shadow") {
                    let _ = cpt::act::mark_shadowed(state, &e.compartment, &e.id);
                }
                // The queue and cpt act list say why it still waits (a key said no: the person's).
                let _ = cpt::act::note_wait(state, &e.compartment, &e.id, &why.message);
                out.push(json!({ "act": format!("{}/{}", e.compartment, e.id), "not_done": why.message }));
            }
        }
    }
    Ok(json!(out))
}

/// `cpt judgment stats | list`.
pub(crate) fn judgment_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt judgment", env_session)?;
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    match args {
        ["stats"] | [] => {
            let s = cpt::judgment::refresh(&root, &state)?;
            // A scoped record is the record of what judges there now (its engine).
            let engines = cpt::judgment::engines_kept(&state)?;
            let rows: Vec<serde_json::Value> = s
                .iter()
                .map(|(j, x)| json!({ "judge": j, "record": x, "agreement": x.agreement(), "engine": engines.get(j).and_then(|e| e.current.as_ref()) }))
                .collect();
            print_json("cpt.judgment-stats/1", &json!(rows));
            Ok(ExitCode::SUCCESS)
        }
        ["list", rest @ ..] => {
            let (_, flags) = flags_of(rest, &["judge"], "cpt judgment list")?;
            let mut rows: Vec<serde_json::Value> = Vec::new();
            let j_filter = flags.get("judge").map(String::as_str);
            audit::each(&root, &mut |l| {
                if l["access"] == cpt::judgment::ACCESS && j_filter.is_none_or(|j| l["judge"] == j) {
                    rows.push(l);
                }
                Ok(true)
            })?;
            print_json("cpt.judgment-list/1", &json!(rows));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["judgment"])),
    }
}

/// `cpt filter check | list | pass`.
pub(crate) fn filter_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt filter", env_session)?;
    let root = root_of(None, cwd)?;
    let config = config_folder()?;
    let state = state_folder()?;
    match args {
        ["check", c, file, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["stage"], "cpt filter check")?;
            let c = cpt::CompartmentId::new(c)?;
            let stage = flags.get("stage").map(String::as_str).unwrap_or("intake");
            if !cpt::filter::STAGES.contains(&stage) {
                return Err(format!("--stage is one of {}", cpt::filter::STAGES.join(", ")).into());
            }
            let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let o = cpt::filter::check(&root, &config, &state, &c, stage, &bytes, json!({ "file": file }))?;
            let pass = o.effective() == cpt::filter::Verdict::Pass;
            print_json("cpt.filter-check/1", &json!(o));
            Ok(if pass { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["list", rest @ ..] | rest @ [] => {
            let (_, flags) = flags_of(rest, &["compartment"], "cpt filter list")?;
            let mut out = Vec::new();
            for (c, _) in cpt::run::compartments(&root)? {
                if flags.get("compartment").is_none_or(|x| x == c.as_str()) {
                    let tree = cpt::store::tree_identity(&root)?;
                    out.extend(cpt::filter::list(&state, &c).into_iter().filter(|o| o.tree == tree).map(|o| json!({ "compartment": c, "outcome": o })));
                }
            }
            print_json("cpt.filter-list/1", &json!(out));
            Ok(ExitCode::SUCCESS)
        }
        ["pass", c, sha, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["reason"], "cpt filter pass")?;
            let reason = flags.get("reason").ok_or("--reason <why it may pass>")?;
            let id = cpt::CompartmentId::new(c)?;
            // The person, or for a program a filter rule naming every kind found (never a
            // secret's: `cpt::filter::rule_may_pass`).
            let kinds = cpt::filter::waiting_kinds(&cpt::store::tree_identity(&root)?, &state, &id, sha);
            if kinds.is_empty() && !person(env_session) {
                return Err(format!("nothing held or flagged in '{c}' with sha256 {sha}").into());
            }
            let subject = format!("{c}:{sha}");
            let a = cpt::autonomy::Ask { decision: "filter", compartment: c, subject: &subject, what: "pass", flags: kinds, ..Default::default() };
            let (by, _) = person_or_rule("cpt filter pass", &a, env_session, &root, None)?;
            let n = cpt::filter::pass(&root, &state, &id, sha, &by, reason)?;
            print_json("cpt.filter-pass/1", &json!({ "compartment": c, "sha256": sha, "passed": n, "by": by }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["filter"])),
    }
}

/// `cpt kit check | install | status | list | detach | reattach | fork | diff | upgrade | search | fetch`.
pub(crate) fn kit_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt kit", env_session)?;
    let config = config_folder()?;
    match args {
        ["fork", name, file, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["as"], "cpt kit fork")?;
            let _lock = cpt::ext::config_lock(&state_folder()?)?;
            let root = root_of(None, cwd).ok();
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            let v = cpt::kit::fork(root.as_deref(), &config, name, file, flags.get("as").map(String::as_str), &by)?;
            print_json("cpt.kit-fork/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["diff", name] => {
            let root = root_of(None, cwd).ok();
            let v = cpt::kit::diff(root.as_deref(), &config, name)?;
            print_json("cpt.kit-diff/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["upgrade", rest @ ..] => {
            let _lock = cpt::ext::config_lock(&state_folder()?)?;
            let root = root_of(None, cwd).ok();
            let state = state_folder()?;
            let root_req = root.clone().ok_or("cpt kit upgrade runs inside the managed tree: the rules, the fetch and the pins are a tree's machinery")?;
            // The decision is `update` naming the kit (OPT_IN: only a rule that names it
            // decides), made before anything is carried. Its subject pins the version, and
            // where an index supplies the artifact, its claimed hash — the fetch is then
            // expected to be exactly it, so what is decided on is what is applied.
            let (name, dir, decided) = match rest {
                [name] => {
                    let accepted = files_accepted(Some(&root_req), &config, &state, env_session)?;
                    let Some(c) = cpt::kit::newer_in_index(&config, name, &accepted)? else {
                        let have = cpt::kit::installed(&config, name).map(|k| k.version).unwrap_or_default();
                        print_json(
                            "cpt.kit-upgrade/1",
                            &serde_json::json!({ "kit": name, "current": true, "version": have, "note": "the origin index claims nothing newer" }),
                        );
                        return Ok(ExitCode::SUCCESS);
                    };
                    let subject = format!("{name}@{}-{}", c["version"].as_u64().unwrap_or_default(), &c["sha256"].as_str().unwrap_or_default()[..12]);
                    let a = cpt::autonomy::Ask { decision: "update", compartment: "*", subject: &subject, what: name, ..Default::default() };
                    let (by, _) = person_or_rule("cpt kit upgrade", &a, env_session, &root_req, None)?;
                    let spec = cpt::kit::index::Spec {
                        name: name.to_string(),
                        version: u32::try_from(c["version"].as_u64().unwrap_or_default()).map_err(|_| "a kit's version is a u32")?,
                        expect: c["sha256"].as_str().map(str::to_owned),
                    };
                    let f = cpt::kit::index::fetch(&root_req, &config, &state, c["index"].as_str().unwrap_or_default(), &spec, &by, &accepted)?;
                    let dir = f["path"].as_str().ok_or("a fetch answers its path")?.to_owned();
                    (name.to_string(), dir, by)
                }
                [name, dir] => {
                    let (_, info) = cpt::kit::load(Path::new(dir))?;
                    let subject = format!("{name}@{}", info["version"].as_u64().unwrap_or_default());
                    let a = cpt::autonomy::Ask { decision: "update", compartment: "*", subject: &subject, what: name, ..Default::default() };
                    let (by, _) = person_or_rule("cpt kit upgrade", &a, env_session, &root_req, None)?;
                    (name.to_string(), dir.to_string(), by)
                }
                _ => return Err(usage_of(&[["kit"].as_slice(), rest].concat())),
            };
            let v = cpt::kit::upgrade(root.as_deref(), &config, &name, Path::new(&dir), &decided)?;
            print_json("cpt.kit-upgrade/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["pack", dir, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["publisher"], "cpt kit pack")?;
            let state = state_folder()?;
            let v = cpt::kit::index::pack(&state, Path::new(dir), flags.get("publisher").map(String::as_str))?;
            print_json("cpt.kit-pack/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["publish", dir, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["to", "publisher"], "cpt kit publish")?;
            let index = flags.get("to").ok_or("--to <index> is required: the index in kit-indexes.toml this goes to")?;
            // Filters, provenance and the decision's record are a tree's machinery, as in fetch.
            let root = root_of(None, cwd)?;
            let state = state_folder()?;
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            let k = cpt::kit::load(std::path::Path::new(dir)).map_err(CptError::from)?.0;
            // The artifact first (packed is content-addressed, so publish reuses this one):
            // the decision's context can then carry what a rule or the person looks at —
            // the hash that goes out, the files it holds, the index it goes to.
            let packed = cpt::kit::index::pack(&state, std::path::Path::new(dir), flags.get("publisher").map(String::as_str))?;
            let sha = packed["sha256"].as_str().ok_or("pack answers no sha256")?;
            let files = packed["files"].as_u64().unwrap_or_default() as u32;
            let subject = format!("{index}/{}@{}/{}", k.name, k.version, &sha[..12]);
            let a = cpt::autonomy::Ask {
                decision: "publish",
                compartment: "*",
                subject: &subject,
                what: index,
                to: Some(index),
                files: Some(files),
                ..Default::default()
            };
            let (by, _) = person_or_rule("cpt kit publish", &a, env_session, &root, None)?;
            let publishing = cpt::kit::index::Publishing { index, by: &by, publisher: flags.get("publisher").map(String::as_str), decided_of: Some(sha) };
            let v = cpt::kit::index::publish(&root, &config, &state, std::path::Path::new(dir), publishing, &accepted)?;
            print_json("cpt.kit-publish/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["search", index, query] => {
            let accepted = files_accepted(find_root(cwd).as_deref(), &config, &state_folder()?, env_session)?;
            let candidates = cpt::kit::index::search(&config, index, query, &accepted)?;
            print_json("cpt.kit-search/1", &json!({ "index": index, "query": query, "candidates": candidates }));
            Ok(ExitCode::SUCCESS)
        }
        ["fetch", index, spec, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["hash"], "cpt kit fetch")?;
            let spec = cpt::kit::index::Spec::parse(spec, flags.get("hash").map(String::as_str))?;
            // The filters that screen what comes in are a tree's machinery, as in cpt filter check.
            let root = root_of(None, cwd)?;
            let state = state_folder()?;
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            let v = cpt::kit::index::fetch(&root, &config, &state, index, &spec, &by, &accepted)?;
            print_json("cpt.kit-fetch/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["check", dir] => {
            let (_, info) = cpt::kit::load(Path::new(dir))?;
            print_json("cpt.kit-check/1", &info);
            Ok(ExitCode::SUCCESS)
        }
        ["install", dir] => {
            let _lock = cpt::ext::config_lock(&state_folder()?)?;
            let root = root_of(None, cwd).ok();
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            let v = cpt::kit::install(root.as_deref(), &config, Path::new(dir), &by)?;
            print_json("cpt.kit-install/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["status", rest @ ..] => {
            let (words, flags) = flags_of(rest, &["compartment"], "cpt kit status")?;
            let [name] = words[..] else { return Err(usage_of(&["kit", "status"])) };
            let root = root_of(None, cwd)?;
            let compartment = match flags.get("compartment") {
                Some(c) => Some(
                    cpt::intake::compartments(&root)?
                        .into_iter()
                        .find(|x| x.id.as_str() == c)
                        .ok_or_else(|| CptError::not_found(format!("'{c}' is not an active compartment")))?,
                ),
                None => None,
            };
            let state = state_dir();
            let mut v = cpt::kit::status(&root, &config, state.as_deref(), name, compartment.as_ref())?;
            // Keep the historical exit code for adoption. Automation also depends on acceptance.
            let accepted = state.and_then(|state| cpt::ext::preview(&config, &state).ok()).map(|s| s.accepted);
            v["extensions_accepted"] = json!(accepted);
            if accepted != Some(true) {
                v["extension_hint"] = json!("cpt ext status: review operator files before cpt ext accept");
            }
            let all = v["ready"] == true;
            print_json("cpt.kit-status/1", &v);
            Ok(if all { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["adopt", rest @ ..] => {
            // Adopting is the person's decision, not TOML by hand: each request of the kit
            // by the mechanism already its own. What may not be written waits in the queue.
            let (words, flags) = flags_of(rest, &["compartment"], "cpt kit adopt")?;
            let [name] = words[..] else { return Err(usage_of(&["kit", "adopt"])) };
            let c = flags.get("compartment").ok_or("cpt kit adopt <name> --compartment <c>")?;
            let root = root_of(None, cwd)?;
            let compartment = cpt::intake::compartments(&root)?
                .into_iter()
                .find(|x| x.id.as_str() == c)
                .ok_or_else(|| CptError::not_found(format!("'{c}' is not an active compartment")))?;
            let state = state_folder()?;
            let session = env_session.map(str::to_owned);
            let root_in = root.clone();
            let label_write = move |_preview: &str, widens: Option<&str>| -> Option<(String, bool)> {
                // Decided exactly as cpt label edit decides it; when who runs this may not
                // write the label (a session, a program without a rule), it is proposed.
                let (what, a) = match widens {
                    None => (
                        "cpt kit adopt that narrows or keeps the label".to_owned(),
                        cpt::autonomy::Ask { decision: "label", compartment: c, subject: c, what: "narrow", ..Default::default() },
                    ),
                    Some(wider) => (
                        format!("cpt kit adopt that widens the label ({wider})"),
                        cpt::autonomy::Ask { decision: "label", compartment: c, subject: c, what: "widen", ..Default::default() },
                    ),
                };
                person_or_rule(&what, &a, session.as_deref(), &root_in, None).ok().map(|(by, rule)| (by, widens.is_some() || !rule))
            };
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            let propose_by = proposer(env_session);
            let v = cpt::kit::adopt(&root, &config, &state, name, &compartment, label_write, &propose_by, &by, cpt::clock::now_unix())?;
            print_json("cpt.kit-adopt/1", &v);
            // What waits for the person is adopting as it should be; a conflict or an error is not.
            let failed = v["requests"].as_array().into_iter().flatten().any(|r| r["status"] == "conflict" || r["status"] == "error");
            Ok(if failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        [action @ ("detach" | "reattach"), name] => {
            let root = root_of(None, cwd)?;
            let _lock = cpt::ext::config_lock(&state_folder()?)?;
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            let v = cpt::kit::relocate(&root, &config, name, *action == "detach", &by)?;
            print_json("cpt.kit-placement/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["list", "detached"] => {
            print_json("cpt.kit-list/1", &json!(cpt::kit::detached(&config)));
            Ok(ExitCode::SUCCESS)
        }
        ["list"] | [] => {
            print_json("cpt.kit-list/1", &json!(cpt::kit::list(&config)));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["kit"])),
    }
}

/// `cpt act list | show | request | read | deliver | withdraw | settle`.
pub(crate) fn act_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt act", env_session)?;
    let root = root_of(None, cwd)?;
    let config = config_folder()?;
    let state = state_folder()?;
    let split = |r: &str| -> Result<(cpt::CompartmentId, String), String> {
        let (c, id) = r.split_once('/').ok_or_else(|| format!("{r:?}: write <compartment>/<action id>"))?;
        Ok((cpt::CompartmentId::new(c)?, id.to_owned()))
    };
    // Who asks. A program may name the extension it runs as (--ext): one the person accepted,
    // whose scopes cover this compartment; the audit log then says which.
    let asks_as = |c: &cpt::CompartmentId, ext: Option<&String>| -> Result<String, CptError> {
        let at_terminal = person(env_session);
        if let Some(ext) = ext {
            let reg = cpt::store::registered(&config, ext)?;
            cpt::ext::registration_accepted(&state, &reg, at_terminal)?;
            cpt::store::scope_ok(&reg, c.as_str(), &root)?;
        }
        Ok(match ext {
            _ if at_terminal => cpt::work::actor(true, None),
            Some(ext) => format!("program:{ext}"),
            None => "program".to_owned(),
        })
    };
    match args {
        ["list", rest @ ..] | rest @ [] => {
            let (_, flags) = flags_of(rest, &["compartment"], "cpt act list")?;
            let mut out = Vec::new();
            for (c, _) in cpt::run::compartments(&root)? {
                if flags.get("compartment").is_none_or(|x| x == c.as_str()) {
                    out.extend(cpt::act::list(&root, &state, &c)?);
                }
            }
            print_json("cpt.act-list/1", &json!(out));
            Ok(ExitCode::SUCCESS)
        }
        ["show", r] => {
            let (c, id) = split(r)?;
            let e = cpt::act::load(&root, &c, &id)?;
            let fate = cpt::act::fates(&state, &c)?.remove(&id);
            let mut shown = json!(e);
            shown["created"] = json!(cpt::clock::rfc3339(e.created));
            print_json("cpt.act-show/1", &json!({ "act": shown, "fate": fate }));
            Ok(ExitCode::SUCCESS)
        }
        ["deliver", r] => {
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            let (c, id) = split(r)?;
            let e = cpt::act::load(&root, &c, &id)?;
            // Held by a filter: let through first, before anyone decides the write.
            if let Some(why) = cpt::filter::person_only_any(&cpt::act::filtered_now(&state, &e)) {
                return Err(format!("{why}; cpt filter list --compartment {c} shows it").into());
            }
            // One its matter left behind is closed, and nobody decides it (no key is turned).
            if let Some(why) = cpt::act::close_if_left(&root, &state, &e, cpt::clock::now_unix())? {
                return Err(CptError::refused(format!("{r} is not made: {why} (it is closed)")));
            }
            let mctx = e.matter.as_deref().map(|m| cpt::act::still_asked(&root, &config, &state, &e, m)).transpose()?;
            let subject = format!("{c}:{id}");
            let a = cpt::act::ask(&e, &subject, mctx.as_ref(), cpt::act::flags_now(&state, &e), cpt::act::terms(&config, &e)?);
            // A program's delivery is a rule's decision, as at a tick: the same keys, the same task,
            // and not while a tick decides a write of this compartment.
            // The keys' task (with what is on record about the matter) is built only for them: a
            // person's delivery neither reads nor depends on it.
            let (_deciding, keys) = if person(env_session) {
                (None, None)
            } else {
                let busy = || CptError::refused(format!("a tick is deciding a write of '{c}' now: try again when it ends (cpt act show {r})"));
                let lock = cpt::act::keys_lock(&state, &c)?.ok_or_else(busy)?;
                // Decided by a tick while this waited: its keys do not read it again.
                if cpt::act::fates(&state, &c)?.get(&id).is_none_or(|f| f.status != cpt::act::Status::Pending) {
                    return Err(CptError::refused(format!("{r} is not pending (cpt act show {r})")));
                }
                (Some(lock), Some((&c, cpt::act::key_task(&root, &state, &e)?)))
            };
            let (by, by_rule) = person_or_rule("cpt act deliver", &a, env_session, &root, keys)?;
            let answer = cpt::act::deliver(&root, &config, &state, &c, &id, &by, cpt::clock::now_unix(), &accepted);
            let outcome = cpt::act::outcome_of(&answer);
            if !by_rule {
                told_queue(&root, &state, &format!("act:{subject}"), "deliver", &by);
            }
            print_json("cpt.act-deliver/1", &json!({ "act": r, "by": by, "outcome": outcome, "answer": answer.as_ref().ok(), "error": answer.as_ref().err() }));
            Ok(if outcome == "ok" { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["request", rest @ ..] => {
            let (words, flags) = flags_of(rest, &["tool", "args", "matter", "ext"], "cpt act request")?;
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            let [c] = words[..] else { return Err(usage_of(&["act", "request"])) };
            let c = cpt::CompartmentId::new(c)?;
            let tool = flags.get("tool").ok_or("--tool <connection>:<tool>")?;
            let (conn, t) = tool.split_once(':').ok_or("--tool is <connection>:<tool>")?;
            let args: serde_json::Value = serde_json::from_str(flags.get("args").map(String::as_str).unwrap_or("{}")).map_err(|e| format!("--args: {e}"))?;
            if !args.is_object() {
                return Err("--args is a JSON object".into());
            }
            let effect = cpt::act::declared(&config, conn, t)?;
            let by = asks_as(&c, flags.get("ext"))?;
            let v = cpt::act::request_now(
                cpt::act::Request {
                    root: &root,
                    config: &config,
                    state: &state,
                    compartment: &c,
                    run: None,
                    connection: conn,
                    tool: t,
                    args: &args,
                    effect,
                    matter: flags.get("matter").map(String::as_str),
                    derived_from: Default::default(),
                    by: &by,
                    ext: flags.get("ext").map(String::as_str),
                    now: cpt::clock::now_unix(),
                },
                &accepted,
            )?;
            let ok = v["done"] == false || v["outcome"] == "ok";
            print_json("cpt.act-request/1", &v);
            Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["read", rest @ ..] => {
            let (words, flags) = flags_of(rest, &["tool", "args", "ext"], "cpt act read")?;
            let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
            let [c] = words[..] else { return Err(usage_of(&["act", "read"])) };
            let c = cpt::CompartmentId::new(c)?;
            let tool = flags.get("tool").ok_or("--tool <connection>:<tool>")?;
            let (conn, t) = tool.split_once(':').ok_or("--tool is <connection>:<tool>")?;
            let args: serde_json::Value = serde_json::from_str(flags.get("args").map(String::as_str).unwrap_or("{}")).map_err(|e| format!("--args: {e}"))?;
            // Only a name in the log here: the person at a terminal needs no registration.
            let by = asks_as(&c, flags.get("ext").filter(|_| !person(env_session)))?;
            let v = cpt::act::read_now(&root, &config, &state, &c, conn, t, &args, &by, &accepted)?;
            let ok = v["outcome"] == "ok";
            print_json("cpt.act-read/1", &v);
            Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["settle", r, word, rest @ ..] => {
            let (_, flags) = flags_of(rest, &["values", "reason"], "cpt act settle")?;
            let made = match *word {
                w if w == cpt::act::MADE => true,
                w if w == cpt::act::NOT_MADE => false,
                _ => return Err(usage_of(&["act", "settle"])),
            };
            let reason = flags.get("reason").filter(|x| !x.trim().is_empty()).ok_or("--reason <what you looked at, and what it showed>")?;
            let (c, id) = split(r)?;
            let e = cpt::act::load(&root, &c, &id)?;
            if !cpt::act::fates(&state, &c)?.get(&id).is_some_and(|f| cpt::act::waits_for_word(&root, &e, f, cpt::clock::now_unix())) {
                return Err(CptError::refused(format!(
                    "{r} is not a finished write whose outcome is unknown (nor one left as being made) and of which nothing was said yet (cpt act show {r})"
                )));
            }
            let values: serde_json::Value = match flags.get("values") {
                Some(v) => serde_json::from_str(v).map_err(|e| format!("--values: {e}"))?,
                None => serde_json::Value::Null,
            };
            // Before anyone decides: values are a made write's, small and plain.
            match (made, values.is_null()) {
                (_, true) => {}
                (true, false) => drop(cpt::matter::check_value(&values).map_err(|e| format!("--values: {e}"))?),
                (false, false) => return Err("--values is for a write that was made".into()),
            }
            // The matter as it is now, for the decision: said after the fact, so not only
            // while its state still lists the write.
            let matter = e.matter.as_deref().and_then(|m| cpt::matter::load(&root, &c).ok()?.remove(m));
            let mctx = matter.as_ref().map(|m| cpt::act::MatterCtx {
                id: m.id.clone(),
                process: m.process.clone(),
                state: m.state.clone(),
                visited: m.visits.keys().cloned().collect(),
                vars: m.vars.clone(),
                entered_seq: m.entered_seq,
            });
            // The person, or a rule whose `what` names this very word (never one that only
            // makes writes).
            let subject = format!("{c}:{id}");
            let mut a = cpt::act::ask(&e, &subject, mctx.as_ref(), cpt::act::flags_now(&state, &e), None);
            a.what = *word;
            let (by, _) = person_or_rule("cpt act settle", &a, env_session, &root, None)?;
            cpt::act::settle(&root, &state, &c, &id, made, &values, reason, &by, cpt::clock::now_unix())?;
            let held = match &matter {
                Some(m) => cpt::autonomy::held(&state, &cpt::matter::scopes(&c, &m.process, &m.id))?.map(|h| h.scope),
                None => None,
            };
            let next = match (&matter, &held) {
                (Some(_), Some(h)) => format!("cpt unhold {h}, then cpt matter tick"),
                (Some(_), None) => "cpt matter tick".to_owned(),
                (None, _) => String::new(),
            };
            print_json("cpt.act-settle/1", &json!({ "act": r, "made": made, "by": by, "matter": e.matter, "held": held, "next": next }));
            Ok(ExitCode::SUCCESS)
        }
        ["withdraw", r] => {
            let (c, id) = split(r)?;
            let by = if person(env_session) { cpt::work::actor(true, None) } else { "program".to_owned() };
            cpt::act::withdraw(&root, &state, &c, &id, &by, cpt::clock::now_unix())?;
            print_json("cpt.act-withdraw/1", &json!({ "act": r, "by": by }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["act"])),
    }
}

/// `cpt fact record <c>/<id> --name <fact> --value <json>`.
pub(crate) fn fact_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt fact record", env_session)?;
    let (words, flags) = flags_of(args, &["name", "value"], "cpt fact record")?;
    let [r] = words[..] else { return Err(usage_of(&["fact", "record"])) };
    let name = flags.get("name").ok_or("say which fact: --name <fact>")?;
    let value: serde_json::Value =
        serde_json::from_str(flags.get("value").ok_or("give its value: --value <json object>")?).map_err(|e| format!("--value is JSON: {e}"))?;
    let root = root_of(None, cwd)?;
    let config = config_folder()?;
    let state = state_folder()?;
    let (c, id) = matter_ref(r, &root)?;
    // Before the fact is recorded: the tick below asks sources and makes writes.
    let accepted = files_accepted(Some(&root), &config, &state, env_session)?;
    let (who, by) = if person(env_session) {
        (cpt::matter::Recorder::Person, cpt::work::actor(true, None))
    } else {
        (cpt::matter::Recorder::Program, "program".to_owned())
    };
    let fact = cpt::matter::give_fact(&root, &config, &state, &c, &id, name, &value, who, &by)?;
    // What it lets pass, at once.
    let tick = cpt::matter::tick(&root, &config, &state, cpt::clock::now_unix(), &accepted)?;
    print_json("cpt.fact/1", &json!({ "matter": r, "fact": fact, "by": by, "tick": tick }));
    Ok(ExitCode::SUCCESS)
}

/// The three flows, once: read the channels (answers, words for the converse roles, the
/// inbox), deliver the envelopes live rules decide, and post the questions that wait.
pub(crate) fn flows_tick(root: &Path, config: &Path, state: &Path, policy: &cpt::autonomy::Policy) -> Result<serde_json::Value, CptError> {
    let scan = cpt::run::CompartmentScan::scan(root)?;
    let compartments = cpt::intake::compartments_from_scan(&scan);
    flows_tick_in(root, config, state, policy, &compartments, &scan)
}

/// [`flows_tick`], using the compartment folders of one tree walk. Sending, receiving and
/// removal still check the labels and files they act on as they are then.
pub(crate) fn flows_tick_in(
    root: &Path,
    config: &Path,
    state: &Path,
    policy: &cpt::autonomy::Policy,
    compartments: &[cpt::intake::Compartment],
    scan: &cpt::run::CompartmentScan,
) -> Result<serde_json::Value, CptError> {
    // One round at a time: a watch and a schedule (or a slow round and the next) must not
    // read the same messages or decide the same envelopes twice.
    let dir = state.join("flows");
    cpt::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let Some(_lock) = cpt::platform::try_lock_file(&dir.join(".lock"))? else {
        return Ok(json!({ "skipped": "another round of the flows is running" }));
    };
    let now = cpt::clock::now_unix();
    let answer = |c: &cpt::CompartmentId, name: &str, m: &cpt::channel::Msg, qid: &str| -> Result<serde_json::Value, String> {
        let q = cpt::queue::get(state, qid)?;
        let via = format!("{c}/{name}");
        let place = q.posted.iter().find(|p| p.channel == name).map(|p| (p.place.clone(), p.id.clone()));
        let reply = |text: &str| {
            if let Some((place, id)) = &place {
                let _ = cpt::channel::say_in(root, config, c, name, place, Some(id), text, qid, compartments);
            }
        };
        if !cpt::queue::answers_here(root, state, config, policy, &q, name) {
            let why = format!("the person's policy does not take answers to '{}' on {via}", q.decision);
            reply(&format!("cpt: not taken here — {why}. Answer at the terminal: cpt queue answer {qid} <word>"));
            audit::append(
                root,
                &json!({ "tool": "cpt queue", "access": "queue", "allowed": false, "event": "answered", "question": qid,
                                         "compartment": c, "decision": q.decision, "via": via, "reason": why }),
            )?;
            return Err(why);
        }
        let (word, note) = q.split_reply(&m.text);
        let by = format!("person:{}@{via}", m.user);
        match cpt::queue::answer(root, state, config, qid, word, note, &by, &via, now) {
            Ok(v) => {
                reply(&format!("cpt: {qid} — done ({})", if word.is_empty() { "answered" } else { word }));
                Ok(v)
            }
            Err(e) => {
                reply(&format!("cpt: {qid} — not done: {e}"));
                Err(e.into())
            }
        }
    };
    let read = cpt::channel::poll_in(root, state, config, now, &answer, &ask_agent(), compartments)?;
    let mut sent = Vec::new();
    let mut errors = Vec::new();
    for (e, f) in cpt::channel::pending_in(state, compartments)? {
        // One envelope that cannot be judged (its channel removed) does not stop the others.
        let _ = f;
        match cpt::channel::refusal_in(root, compartments, &e) {
            Ok(None) => {}
            Ok(Some(_)) => continue,
            Err(err) => {
                errors.push(format!("envelope {}: {err}", e.id));
                continue;
            }
        }
        let subject = format!("{}:{}", e.compartment, e.id);
        let matter = match e.matter_now(root) {
            Ok(m) => m,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        let a = e.ask(&subject, matter.as_ref(), e.flags(state));
        let Ok((dir, _)) = cpt::channel::channel_of_in(root, compartments, &e.compartment, &e.channel) else { continue };
        // Held by a filter: the person's (cpt queue), before any rule is asked.
        if e.held(state).is_some() {
            continue;
        }
        let task = key_task(&cpt::channel::envelope_path(&dir, &e.id), &format!("it is sent on the channel '{}' to {}", e.channel, e.to));
        // Otherwise the person decides (a rule in the shadow recorded, once, what it would do).
        if let Ok(by) = by_rule("send", &a, root, Some((&e.compartment, task))) {
            match cpt::channel::deliver_in(root, state, config, &e, &by, now, compartments) {
                Ok(posted) => sent.push(json!({ "envelope": e.id, "by": by, "posted": posted })),
                Err(err) => sent.push(json!({ "envelope": e.id, "error": err })),
            }
        }
    }
    // What was decided before and may not have arrived, where the receiver takes an id once.
    let (again, not_known) = cpt::channel::resend_in(root, state, config, compartments)?;
    sent.extend(again);
    cpt::queue::sync_in(root, state, now, compartments, scan)?;
    let mut informed = cpt::queue::inform_holds_in(root, state, now, compartments)?;
    informed.extend(not_known);
    // A loop that stopped: its compartment's queue (and channels) hear of it.
    match cpt::loops::inform_stalled(state, config, now) {
        Ok(q) => informed.extend(q),
        Err(e) => errors.push(format!("loops: {e}")),
    }
    let posted = cpt::queue::post_in(root, state, config, policy, compartments)?;
    let reminded = cpt::queue::remind_in(root, state, config, policy, now, compartments)?;
    let expired = cpt::keep::apply_in(root, state, now, compartments)?;
    Ok(json!({ "read": read, "sent": sent, "posted": posted, "reminded": reminded, "informed": informed, "expired": expired, "errors": errors }))
}
