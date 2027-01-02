//! `cpt autonomy`: the rules that decide for a person, and their tick.

use crate::*;

/// `cpt autonomy`: the person's policy, what it decided, and the samples to check.
pub(crate) fn autonomy_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt autonomy is the operator's, outside cpt run"));
    }
    let config = config_folder()?;
    let state = state_folder()?;
    // The templates come before the policy is read: init is how a first one is made.
    match args {
        ["templates"] => {
            print_json("cpt.autonomy-templates/1", &json!(cpt::templates::catalog(&config)?));
            return Ok(ExitCode::SUCCESS);
        }
        ["init", rest @ ..] => {
            // Writing the policy is the person's: it is what they answer for.
            people_only("cpt autonomy init", env_session)?;
            let (mut name, mut owner, mut tz, mut replace) = (cpt::templates::DEFAULT, None, cpt::autonomy::DEFAULT_TZ, false);
            let mut i = 0;
            while i < rest.len() {
                match (rest[i], rest.get(i + 1)) {
                    ("--template", Some(v)) => (name, i) = (v, i + 1),
                    ("--owner", Some(v)) => (owner, i) = (Some(*v), i + 1),
                    ("--tz", Some(v)) => (tz, i) = (v, i + 1),
                    ("--replace", _) => replace = true,
                    _ => return Err(usage_of(&["autonomy", "init"])),
                }
                i += 1;
            }
            let owner = owner.ok_or("--owner names the person who answers for the rules")?;
            let _lock = cpt::ext::config_lock(&state)?;
            let root = find_root(cwd);
            let accepting = cpt::autonomy::accepted::writing(root.as_deref(), &config, &state, &cpt::proposal::policy_now(&config)?)?;
            let v = cpt::templates::install(&config, name, owner, tz, replace, cpt::clock::now_unix())?;
            let by = cpt::work::actor(true, None);
            let sha256 = v["written"][0]["sha256"].as_str().unwrap_or_default();
            cpt::autonomy::accepted::replaced(&config, &state, &accepting, sha256, &by);
            if let Some(root) = root {
                audit::append(
                    &root,
                    &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "policy-changed", "template": name,
                    "written": v["written"], "by": by }),
                )?;
            }
            print_json("cpt.autonomy-init/1", &v);
            if v["written"].as_array().is_some_and(|files| files.len() > 1) {
                cpt::diag::note("ext.packs", "the control packs are the operator's files: cpt ext accept takes them in");
            }
            return Ok(ExitCode::SUCCESS);
        }
        // Read from the log alone: it needs no policy, and finds runs from before one.
        ["doubtful", dir @ ..] if dir.len() <= 1 => {
            let root = root_of(dir.first().copied(), cwd)?;
            print_json("cpt.autonomy-doubtful/1", &cpt::doubtful::listing(&root, &config, &state)?);
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    // What changed outside cpt is looked at and accepted also when it does not load here.
    match args {
        ["changes"] => {
            operator_program("cpt autonomy changes", env_session)?;
            print_json("cpt.autonomy-changes/1", &cpt::autonomy::accepted::changes(find_root(cwd).as_deref(), &config, &state)?);
            return Ok(ExitCode::SUCCESS);
        }
        ["accept"] | ["accept", "--shown", _] => {
            // Ratifying the rules is never a rule's (cpt::autonomy::NEVER).
            people_only("cpt autonomy accept", env_session)?;
            let shown = match args.get(2) {
                Some(s) => Some(cpt_client::sha256_pin(s).ok_or_else(|| CptError::usage("--shown takes the fingerprint cpt autonomy changes gave"))?),
                None => None,
            };
            let root = find_root(cwd);
            let (by, was) = (cpt::work::actor(true, None), cpt::autonomy::accepted::changes(root.as_deref(), &config, &state)?);
            let now = cpt::autonomy::accepted::accept(root.as_deref(), &config, &state, shown.as_deref(), &by)?;
            print_json("cpt.autonomy-accept/1", &json!({ "accepted": now.accepted, "sha256": now.sha256, "by": now.by, "at": now.at, "was": was }));
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    let policy = cpt::autonomy::load(&config)?;
    match args {
        [] | ["show"] => {
            let accepted = cpt::autonomy::accepted::preview(&config, &state)?;
            let policy = cpt::autonomy::accepted::as_in_force(&state, policy);
            print_json(
                "cpt.autonomy/1",
                &json!({ "file": config.join(cpt::autonomy::POLICY_FILE), "exists": config.join(cpt::autonomy::POLICY_FILE).is_file(), "policy": policy, "accepted": accepted,
                "holds": cpt::autonomy::holds(&state)?, "delegable": cpt::autonomy::DELEGABLE,
                "planned": cpt::autonomy::PLANNED, "never": cpt::autonomy::NEVER }),
            );
        }
        ["digest", rest @ ..] => {
            let since = match rest {
                [] => cpt::clock::rfc3339(cpt::clock::now_unix() - 86_400),
                ["--since", d] => since_arg(d)?,
                _ => return Err(usage_of(&["autonomy", "digest"])),
            };
            print_json("cpt.autonomy-digest/1", &cpt::autonomy::digest(&state, &policy, &since)?);
        }
        ["samples"] => print_json("cpt.autonomy-samples/1", &json!(cpt::autonomy::samples(&state)?)),
        ["schema", kind] => {
            let k = match *kind {
                "pack" => cpt::cedar::Kind::Pack,
                "gate" => cpt::cedar::Kind::Gate,
                _ => return Err(usage_of(&["autonomy", "schema"])),
            };
            print!("{}", k.schema_text());
        }
        ["verify", "--prove", rest @ ..] => {
            let which = match rest {
                [] => cpt::analyze::default_solver(),
                ["--solver", w] => w.to_string(),
                _ => return Err(usage_of(&["autonomy", "verify"])),
            };
            let props = std::fs::read_to_string(config.join(cpt::analyze::PROPERTIES_FILE)).ok();
            let gate = cpt::gate::load(&config)?.and_then(|g| g.cedar);
            let r = cpt::analyze::prove_with_config(&policy, props.as_deref(), gate.as_deref(), &which, Some((&config, &state)))?;
            let ok = r.ok;
            print_json("cpt.autonomy-proof/1", &json!(r));
            if !ok {
                return Ok(ExitCode::from(1));
            }
        }
        ["verify"] => {
            // Reading them checked them: forbid only, valid against the schemas in strict mode.
            let gate = cpt::gate::load(&config)?;
            let packs: serde_json::Map<String, serde_json::Value> = policy
                .packs
                .keys()
                .map(|n| (n.clone(), json!({ "toml": config.join("controls").join(format!("{n}.toml")).is_file(), "cedar": policy.cedar_policies.get(n) })))
                .collect();
            let gate_cedar = match gate.as_ref().and_then(|g| g.cedar.as_deref()) {
                Some(t) => Some(cpt::cedar::Forbids::parse(cpt::cedar::Kind::Gate, t, "gate.cedar")?.names),
                None => None,
            };
            // Inside a tree: what the policy names must be there.
            let unmatched = match root_of(None, cwd) {
                Ok(root) => cpt::autonomy::unmatched(&policy, &cpt::intake::compartments(&root)?),
                Err(_) => Vec::new(),
            };
            let ok = unmatched.is_empty();
            print_json(
                "cpt.autonomy-verify/1",
                &json!({
                    "ok": ok, "owner": policy.owner, "rules": policy.rules.len(), "dropped": policy.dropped, "packs": packs,
                    "gate": gate.as_ref().map(|g| json!({ "program": !g.command.is_empty(), "points": g.points, "cedar": gate_cedar })),
                    "unmatched": unmatched,
                    "note": "control packs and the gate only forbid: they cannot widen what cpt or the rules allow",
                }),
            );
            if !ok {
                return Ok(ExitCode::from(1));
            }
        }
        ["tick", dir @ ..] if dir.len() <= 1 => {
            let root = root_of(dir.first().copied(), cwd)?;
            print_json("cpt.autonomy-tick/1", &autonomy_tick(&root, &files_accepted(Some(&root), &config, &state, env_session)?)?);
        }
        ["propose"] => {
            // Rules for the person's policy, which waits for their apply or reject in the queue.
            let root = root_of(None, cwd)?;
            let input = stdin_request("cpt autonomy propose")?;
            let v: serde_json::Value =
                serde_json::from_str(&input).map_err(|e| format!("cpt autonomy propose reads {{\"rules\": \"[[rule]] ...\", \"why\": ...}}: {e}"))?;
            let (config, state) = (config_folder()?, state_folder()?);
            // Shown under the person's own compartment, else the session's, else the first.
            let all = cpt::intake::compartments(&root)?;
            let under = all
                .iter()
                .find(|c| c.label.personal)
                .or_else(|| all.iter().find(|c| env_session.is_some_and(|s| c.id.as_str() == s)))
                .or(all.first())
                .map(|c| c.id.clone())
                .ok_or("no active compartment to show it under")?;
            let p = cpt::proposal::propose_policy(
                &root,
                &config,
                &state,
                &under,
                v["rules"].as_str().ok_or("rules")?,
                v["why"].as_str().unwrap_or_default(),
                &proposer(env_session),
                cpt::clock::now_unix(),
            )?;
            cpt::queue::sync(&root, &state, cpt::clock::now_unix())?;
            print_json("cpt.proposal/1", &serde_json::to_value(&p).map_err(|e| e.to_string())?);
            cpt::diag::note("proposal", format!("proposed as {}: it waits in cpt queue for the person's apply or reject", p.id));
        }
        ["allow", decision, rest @ ..] => {
            people_only("cpt autonomy allow", env_session)?;
            if !cpt::autonomy::DELEGABLE.contains(decision) {
                return Err(CptError::usage(format!(
                    "{decision:?} is not a decision a rule takes (cpt autonomy show lists them); one of {}",
                    cpt::autonomy::DELEGABLE.join(", ")
                )));
            }
            let mut rule = cpt::remember::base_for(decision, "*");
            rule.mode = cpt::autonomy::Mode::Shadow;
            let mut i = 0;
            while i < rest.len() {
                let val = || rest.get(i + 1).copied().ok_or_else(|| usage_of(&["autonomy", "allow"]));
                match rest[i] {
                    "--compartment" => {
                        rule.compartment = val()?.into();
                        i += 1;
                    }
                    "--recipe" => {
                        rule.recipe = Some(val()?.into());
                        i += 1;
                    }
                    "--source" => {
                        rule.source = Some(val()?.into());
                        i += 1;
                    }
                    "--advice" => {
                        rule.advice = Some(val()?.into());
                        i += 1;
                    }
                    "--hours" => {
                        rule.hours = Some(val()?.into());
                        i += 1;
                    }
                    "--daily" => {
                        rule.daily = Some(val()?.parse().map_err(|_| CptError::usage("--daily is a number"))?);
                        i += 1;
                    }
                    "--sample" => {
                        rule.sample = val()?.parse().map_err(|_| CptError::usage("--sample is a share, 0 to 1"))?;
                        i += 1;
                    }
                    "--to" => {
                        rule.to.push(val()?.into());
                        i += 1;
                    }
                    "--tool" => {
                        rule.tools.push(val()?.into());
                        i += 1;
                    }
                    "--what" => {
                        rule.what.push(val()?.into());
                        i += 1;
                    }
                    "--key" => {
                        rule.keys.push(val()?.into());
                        i += 1;
                    }
                    "--live" => rule.mode = cpt::autonomy::Mode::Live,
                    "--irreversible" => rule.irreversible = true,
                    _ => return Err(usage_of(&["autonomy", "allow"])),
                }
                i += 1;
            }
            // What the fields combine into is the policy loader's to judge once, as for a
            // rule written in the file: advice with the wrong decision, a key where none
            // applies, a `what` no operation has. The other fields (`files`, `keep_days`,
            // the record windows, ...) are written in autonomy.toml itself.
            let root = root_of(None, cwd)?;
            let by = cpt::work::actor(true, None);
            let mut v = cpt::proposal::write_rule(&root, &config, &state, &rule, &by)?;
            v["summary"] = json!(cpt::remember::summary(&rule));
            print_json("cpt.autonomy-allow/1", &v);
        }
        ["mode", id, word] => {
            people_only("cpt autonomy mode", env_session)?;
            let mode = match *word {
                "live" => cpt::autonomy::Mode::Live,
                "shadow" => cpt::autonomy::Mode::Shadow,
                _ => return Err(usage_of(&["autonomy", "mode"])),
            };
            let root = root_of(None, cwd)?;
            print_json("cpt.autonomy-mode/1", &cpt::proposal::set_rule_mode(&root, &config, &state, id, mode, &cpt::work::actor(true, None))?);
        }
        ["remove", id] => {
            people_only("cpt autonomy remove", env_session)?;
            let root = root_of(None, cwd)?;
            print_json("cpt.autonomy-remove/1", &cpt::proposal::remove_rule(&root, &config, &state, id, &cpt::work::actor(true, None))?);
        }
        ["check", n, verdict, rest @ ..] => {
            people_only("cpt autonomy check", env_session)?;
            let n: u64 = n.parse().map_err(|_| "the decision's number, from cpt autonomy samples")?;
            let agree = match *verdict {
                "agree" => true,
                "disagree" => false,
                _ => return Err(usage_of(&["autonomy", "check"])),
            };
            let note = match rest {
                [] => String::new(),
                ["--note", t @ ..] => t.join(" "),
                _ => return Err(usage_of(&["autonomy", "check"])),
            };
            let root = root_of(None, cwd)?;
            let held = cpt::autonomy::check(&root, &state, &policy, n, agree, &note, &cpt::work::actor(true, None))?;
            print_json("cpt.autonomy-check/1", &json!({ "n": n, "agreed": agree, "held": held }));
        }
        _ => return Err(usage_of(&["autonomy", args.first().copied().unwrap_or("")])),
    }
    Ok(ExitCode::SUCCESS)
}

/// What cpt does on its own when the person's rules say so: dispose of what ended
/// agreements left, prune sealed log segments past a rule's keep_days, tell of and close
/// compartments past their until. Only rules decide
/// here, even when a person runs it.
pub(crate) fn autonomy_tick(root: &Path, accepted: &cpt::ext::Accepted) -> Result<serde_json::Value, CptError> {
    let config = config_folder()?;
    let state = state_folder()?;
    let mut done = lent_tick(root, &state, cpt::clock::now_unix())?;
    let policy = cpt::autonomy::load(&config)?;
    let today = cpt::clock::today(root)?;
    // A full segment is sealed here too, as at a launch: a tree that only the tick and
    // outside clients work in (no `cpt run`) would otherwise keep one segment that only grows.
    if let Some(s) = cpt::index::seal(root, false)? {
        cpt::diag::note("audit.sealed", format!("the audit log's segment {} was sealed ({} lines)", s.file_name(), s.last - s.first + 1));
    }
    if policy.rules.iter().any(|r| r.covers("dispose")) {
        for ag in cpt::agreement::load(root)?.into_iter().filter(|a| !a.in_force(&today)) {
            let h = cpt::dispose::holdings(root, &ag.id, &today)?;
            if h.is_empty() {
                continue;
            }
            if h.conversations.iter().any(|c| c.running) {
                done.push(json!({ "decision": "dispose", "agreement": ag.id, "skipped": "sessions that took it in are running" }));
                continue;
            }
            let a = cpt::autonomy::Ask { decision: "dispose", compartment: h.reader.as_str(), subject: &ag.id, what: "dispose", ..Default::default() };
            match by_rule("dispose", &a, root, None) {
                Ok(by) => {
                    cpt::usage::settle(root, &config, &state, None).map_err(|e| format!("usage could not be recorded first, so nothing is deleted: {e}"))?;
                    let d = cpt::dispose::dispose(root, Some((&config, accepted)), &ag.id, &today, &by)?;
                    done.push(json!({ "decision": "dispose", "agreement": ag.id, "by": by, "result": d }));
                }
                Err(e) => done.push(json!({ "decision": "dispose", "agreement": ag.id, "not_done": e.to_string() })),
            }
        }
    }
    let t = cpt::clock::days_of(&today).ok_or("today is no date")?;
    for keep in policy.rules.iter().filter(|r| r.covers("prune")).filter_map(|r| r.rule.keep_days) {
        let before = cpt::clock::date((t - keep as i64) * 86_400);
        let seals = audit::seals(root)?;
        let n = seals.iter().filter(|s| s.to.as_str() < before.as_str() && audit::segment_path(root, s).exists()).count();
        if n == 0 {
            continue;
        }
        let a = cpt::autonomy::Ask { decision: "prune", compartment: "*", subject: &before, what: "prune", age_days: Some(keep), ..Default::default() };
        match by_rule("prune", &a, root, None) {
            Ok(by) => {
                audit::verify(root).map_err(|e| CptError::audit_log(format!("the log does not verify, so nothing is removed: {e}")))?;
                let gone = cpt::judgment::prune_log(root, &state, &before, &by)?;
                done.push(json!({ "decision": "prune", "before": before, "by": by, "removed": gone }));
            }
            Err(e) => done.push(json!({ "decision": "prune", "before": before, "not_done": e.to_string() })),
        }
    }
    // Compartments near or past their until (see cpt::expiry): told, recorded, closed by a rule.
    let scan = cpt::run::CompartmentScan::scan(root)?;
    let ends = cpt::expiry::tick_in(
        root,
        &state,
        &today,
        cpt::clock::now_unix(),
        &|id, label| {
            // end = "handover": a bundle to each place first, by a handover rule (pack takes the
            // label lock itself, so this comes before the lock below).
            if label.end == cpt::expiry::End::Handover && !cpt::handover::handed_over(root, id)? {
                let mut why = Vec::new();
                // Only where the last bundle no longer holds out/ as it is: one waiting on its
                // ack is not made again.
                for (to, covers, _) in cpt::handover::standing(root, id)? {
                    if covers {
                        continue;
                    }
                    if let Err(e) = handover_pack(root, id, &to, None) {
                        why.push(format!("{to}: {e}"));
                    }
                }
                if !cpt::handover::handed_over(root, id)? {
                    let waits = if why.is_empty() { "the other side's ack (cpt handover ack)".to_owned() } else { why.join("; ") };
                    return Err(format!("not closed: '{id}' is not handed over yet: {waits}"));
                }
            }
            // A close rule that may delete the data says so; without one the data stays.
            // One in the shadow asks for nothing: it would keep a live rule from closing.
            let delete_data = policy.rules.iter().any(|r| {
                r.covers("close")
                    && r.rule.mode == cpt::autonomy::Mode::Live
                    && r.rule.delete_data
                    && (r.rule.compartment == "*" || r.rule.compartment == id.as_str())
            });
            // The person may have extended its until since the tick read it: read it again under
            // the lock cpt label set takes, and decide and close only what is still past its grace
            // (and, for a handover, still handed over: out/ as the last bundle holds it).
            let _lock = cpt::label::lock(root, id.as_str())?;
            let (l, phase) = cpt::expiry::of(root, id)?;
            if phase != cpt::expiry::Phase::Ended {
                return Err(format!("not closed: '{id}' is {} now (until {})", serde_json::json!(phase.as_str()), l.until.as_deref().unwrap_or("none")));
            }
            let handed_over = cpt::handover::handed_over(root, id)?;
            if l.end == cpt::expiry::End::Handover && !handed_over {
                return Err(format!("not closed: '{id}''s out/ changed since its last bundle"));
            }
            let backed_up = cpt::backup::backed_up(root, id)?;
            // A pack that wants a handover or a backup before the data goes: without it, close
            // keeps the data.
            let delete_data = delete_data
                && (handed_over || !policy.rules.iter().any(|r| r.covers("close") && r.requires_handover.is_some()))
                && (backed_up || !policy.rules.iter().any(|r| r.covers("close") && r.requires_backup.is_some()));
            let a = cpt::autonomy::Ask {
                decision: "close",
                compartment: id.as_str(),
                subject: id.as_str(),
                what: "close",
                delete_data,
                handed_over,
                backed_up,
                ..Default::default()
            };
            let by = by_rule("close", &a, root, None).map_err(|e| e.to_string())?;
            let r = cpt::life::close(root, id, &state.join("agents"), &config, delete_data, &by)?;
            serde_json::to_value(&r).map_err(|e| e.to_string())
        },
        &scan,
    )?;
    // Backups whose every has passed, by backup rules (after the closes: a closed one is not
    // backed up again).
    match backups_tick_in(root, &policy, cpt::clock::now_unix(), accepted, &scan) {
        Ok(b) => done.extend(b),
        Err(e) => done.push(json!({ "decision": "backup", "error": e.to_string() })),
    }
    let flow_compartments = cpt::intake::compartments_from_scan(&scan);
    let flows = flows_tick_in(root, &config, &state, &policy, &flow_compartments, &scan)?;
    // The keys' records, where rules read them (key_record, context.keys_weakest).
    cpt::judgment::refresh(root, &state)?;
    let acts = acts_tick_in(root, &config, &state, accepted, &scan)?;
    let matters = cpt::matter::tick_in(root, &config, &state, cpt::clock::now_unix(), accepted, &flow_compartments, &scan)?;
    // Deliveries left waiting (a hold since lifted, a rule written later) that a live
    // review_delivered rule takes now: as `cpt work review --auto` would, without anyone running it.
    match cpt::handoff::review_delivered_by_rules_in(root, &state, &policy, &flow_compartments) {
        Ok(reviewed) => done.extend(reviewed),
        Err(e) => done.push(json!({ "decision": "review", "error": e })),
    }
    // Changes that widen a label inside its frame. As below, a failure does not stop the rest.
    match widen_tick(root, &config, &state, &policy) {
        Ok(widened) => done.extend(widened),
        Err(e) => done.push(json!({ "decision": "label", "error": e.to_string() })),
    }
    // Sessions' questions an answer rule takes (after the flows: answers read from channels
    // first). A failure here is reported and does not stop the rest of the tick.
    match answer_by_rules_in(root, None, false, &flow_compartments) {
        Ok(answered) => done.extend(answered),
        Err(e) => done.push(json!({ "decision": "answer", "error": e.to_string() })),
    }
    // The operator's own doubtful patterns (doubtful.toml), over the lines since the last tick.
    let doubtful = match cpt::doubtful::tick(root, &config, &state) {
        Ok(told) => json!(told),
        Err(e) => json!({ "error": e }),
    };
    Ok(json!({ "done": done, "ends": ends, "flows": flows, "acts": acts, "matters": matters, "doubtful": doubtful }))
}
