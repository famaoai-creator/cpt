//! `cpt work`: works, their runs, reviews and releases.

use crate::*;

pub(crate) fn work_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use cpt::work::{self, Criterion};
    match rest {
        [] => return Err(usage_of(&["work"])),
        ["run", args @ ..] => return work_run(args, cwd, env_session),
        ["list", args @ ..] if env_session.is_none() && !under_a_session() => return work_list(args, cwd),
        ["stats", args @ ..] => {
            let (mut compartment, mut dir, mut since) = (None, None, None);
            let mut it = args.iter();
            while let Some(a) = it.next() {
                match (*a, it.clone().next()) {
                    ("--compartment", Some(v)) => {
                        compartment = Some(cpt::CompartmentId::new(v)?);
                        it.next();
                    }
                    ("--since-line", Some(v)) => {
                        since = Some(v.parse::<u64>().ok().filter(|n| *n >= 1).ok_or("--since-line is an audit log line, from 1")?);
                        it.next();
                    }
                    (w, _) if !w.starts_with("--") && dir.is_none() => dir = Some(w),
                    _ => return Err(usage_of(&["work", "stats"])),
                }
            }
            if env_session.is_some() {
                return Err("cpt work stats reads every compartment's works: run it outside cpt run".into());
            }
            let root = root_of(dir, cwd)?;
            print_json("cpt.work-stats/1", &json!(cpt::handoff::stats(&root, compartment.as_ref(), since)?));
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    // Resolve an explicit review target only for operators. Use the same review
    // paths (including automatic rules and interactive checks) as a local review.
    let normalized;
    let target;
    let mut expected = None;
    let (rest, cwd) = match rest {
        ["review", "--compartment", name, id, tail @ ..] | ["review", id, "--compartment", name, tail @ ..] => {
            operator_program("cpt work review --compartment", env_session)?;
            let id_of = cpt::CompartmentId::new(name)?;
            let root = root_of(None, cwd)?;
            target = cpt::intake::compartments(&root)?
                .into_iter()
                .find(|c| c.id == id_of)
                .ok_or_else(|| CptError::not_found(format!("no active compartment '{id_of}'")))?;
            expected = Some((root, id_of));
            normalized = [&["review", *id][..], tail].concat();
            (normalized.as_slice(), target.dir.as_path())
        }
        _ => (rest, cwd),
    };
    let session = hook::session_for(env_session, cwd)?;
    let p = work::place(session.as_ref(), cwd)?;
    if expected.is_some_and(|(root, id)| p.root != root || p.compartment != id) {
        return Err(CptError::refused("review target changed; check the compartment"));
    }
    if let ["handoff", spec, reader, agreement, tail @ ..] = rest {
        operator_program("cpt work handoff", env_session)?;
        let config = config_folder()?;
        let (target, tail) = match tail {
            ["--kit", kit, "--format", format, rest @ ..] => (Some(work::transfer::KitTarget { kit, format, config: &config }), rest),
            _ => (None, tail),
        };
        let apply = match tail {
            [] => None,
            ["--apply", hash] if cpt_client::is_sha256(hash) => Some(*hash),
            _ => return Err(usage_of(&["work", "handoff"])),
        };
        let (id, n) = spec.split_once(':').ok_or_else(|| CptError::usage("expected Work:criterion"))?;
        let criterion = n.parse::<usize>().map_err(|_| CptError::usage("invalid artifact index"))?;
        let reader = cpt::CompartmentId::new(reader)?;
        let req = work::transfer::Request { work: id, criterion, reader: &reader, agreement };
        let result = work::transfer::handoff_to(&p, &state_folder()?, req, target.as_ref(), apply, |path, sha| {
            approve_share(&p.root, &p.compartment, path, &reader, env_session, Some(sha)).map(|(by, _)| by)
        })?;
        print_json("cpt.work-handoff/1", &result);
        return Ok(ExitCode::SUCCESS);
    }
    let run = std::env::var("CPT_RUN").ok();
    let by = work::actor(person(env_session), run.as_deref());
    let note_of = |args: &[&str]| match args {
        ["--note", n] => Ok(n.to_string()),
        [] => Ok(String::new()),
        _ => Err("expected --note <text>".to_owned()),
    };
    match rest {
        ["open", args @ ..] => {
            let (mut goal, mut c, mut source_ref, mut source_hash) = (None, Vec::new(), None, None);
            let mut decisions: Vec<String> = Vec::new();
            let mut it = args.iter();
            while let Some(a) = it.next() {
                let mut val = || it.next().map(|v| v.to_string()).ok_or(format!("{a} needs a value"));
                match *a {
                    // The answer is always JSON; --json is still taken, as before.
                    "--json" => {}
                    "--goal" => goal = Some(val()?),
                    "--artifact" => c.push(Criterion::Artifact(PathBuf::from(val()?))),
                    "--check" => c.push(Criterion::Check(val()?)),
                    "--ask" => c.push(Criterion::Ask(val()?)),
                    "--ref" => source_ref = Some(val()?),
                    "--source-sha256" => source_hash = Some(val()?),
                    "--decision" => decisions.push(val()?),
                    other => return Err(CptError::usage(format!("unexpected argument {other:?}"))),
                }
            }
            let goal = goal.ok_or("--goal is required")?;
            for d in &decisions {
                if let Err(why) = cpt::ledger::stands(&p.root, &p.compartment, d)? {
                    return Err(format!("{d} does not stand ({why})").into());
                }
            }
            let id = match (source_ref, source_hash) {
                (None, None) => work::open(&p, &goal, c, &by)?,
                (Some(reference), Some(sha256)) if env_session.is_none() && !under_a_session() => {
                    work::open_referenced(&p, &goal, c, &by, work::SourceReference { reference, sha256 })?
                }
                _ => return Err("referenced Work requires --ref and --source-sha256 from an operator process".into()),
            };
            if !decisions.is_empty() {
                work::basis(&p, &id, &decisions, &by)?;
            }
            let w = work::show(&p, &id)?;
            print_json(
                "cpt.work-open/1",
                &json!({
                    "work": id, "compartment": p.compartment, "managed_root": p.root,
                    "opened_sha256": w.opened_sha256, "source": w.source,
                }),
            );
        }
        ["basis", id, decisions @ ..] if !decisions.is_empty() => {
            let d: Vec<String> = decisions.iter().map(|x| x.to_string()).collect();
            work::basis(&p, id, &d, &by)?;
            print_json("cpt.work/1", &serde_json::to_value(work::show(&p, id)?).map_err(|e| e.to_string())?);
        }
        ["list"] => {
            let items: Vec<serde_json::Value> =
                work::load(&p.root, &p.compartment)?.values().map(|w| json!({ "id": w.id, "status": w.status, "goal": w.goal })).collect();
            print_json("cpt.work-list/1", &json!(items));
        }
        ["show", id] if env_session.is_none() && !under_a_session() => {
            let works = work::load(&p.root, &p.compartment)?;
            let w = works.get(*id).ok_or_else(|| CptError::not_found(format!("no work {id} in compartment '{}'", p.compartment)))?;
            let mut row = serde_json::to_value(w).map_err(|e| format!("cannot serialize work {id}: {e}"))?;
            observations(&mut row, &p, w, &mut work::input::Budget::single(), work::input::conflicts(&works).contains(id));
            print_json("cpt.work/1", &row);
        }
        ["show", id] => print_json("cpt.work/1", &serde_json::to_value(work::show(&p, id)?).map_err(|e| e.to_string())?),
        ["scope"] => {
            operator_program("cpt work scope", env_session)?;
            print_json("cpt.work-scope/1", &json!({ "compartment": p.compartment, "managed_root": p.root }));
        }
        ["inventory"] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt work inventory is for an operator process"));
            }
            let items: Vec<_> = work::load(&p.root, &p.compartment)?
                .into_values()
                .map(|w| {
                    json!({
                        "work": w.id, "status": w.status, "revision": w.reworks, "opened_sha256": w.opened_sha256,
                    })
                })
                .collect();
            print_json(
                "cpt.work-inventory/1",
                &json!({
                    "compartment": p.compartment, "managed_root": p.root, "items": items,
                }),
            );
        }
        ["accepted-artifacts", specs @ ..] => {
            if env_session.is_some() || under_a_session() || specs.is_empty() || specs.len() > 128 {
                return Err("cpt work accepted-artifacts requires 1–128 Work:criterion references from an operator process".into());
            }
            let mut items = Vec::with_capacity(specs.len());
            for spec in specs {
                let (id, criterion) = spec.split_once(':').ok_or("expected Work:criterion")?;
                let criterion = criterion.parse::<usize>().map_err(|_| "criterion must be an artifact index")?;
                let artifact = work::accepted_artifact_proof(&p, id, criterion).ok();
                items.push(json!({"work": id, "criterion": criterion, "artifact": artifact}));
            }
            print_json("cpt.accepted-artifacts/1", &json!({"compartment": p.compartment, "items": items}));
        }
        ["fingerprint", id] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt work fingerprint is for an operator process"));
            }
            let w = work::show(&p, id)?;
            let hashes = w
                .criteria
                .iter()
                .enumerate()
                .filter_map(|(n, c)| match c {
                    Criterion::Artifact(path) => Some((n, work::fingerprint_artifact(path).ok().map(|(hash, _)| hash))),
                    _ => None,
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            print_json(
                "cpt.work-fingerprint/1",
                &json!({
                    "work": w.id, "revision": w.reworks, "hashes": hashes,
                }),
            );
        }
        ["checkpoint", id] => {
            let point = serde_json::from_str(&stdin_request("work checkpoint")?).map_err(|_| "expected a checkpoint JSON object")?;
            work::local_checkpoint(&p, id, point, &by, run.as_deref())?;
            print_json("cpt.work/1", &json!(work::show(&p, id)?));
        }
        ["evidence", id, n, args @ ..] => {
            let n: usize = n.parse().map_err(|_| "criterion must be a number")?;
            print_json("cpt.work/1", &serde_json::to_value(work::evidence(&p, id, n, &note_of(args)?, &by)?).map_err(|e| e.to_string())?);
        }
        ["deliver", id, args @ ..] => {
            // The answer is always JSON; --json is still taken, as before.
            let (mut note, mut unchanged) = ("", None);
            let mut it = args.iter().copied().filter(|a| *a != "--json");
            while let Some(a) = it.next() {
                match (a, it.next()) {
                    ("--note", Some(v)) => note = v,
                    ("--unchanged", Some(v)) => unchanged = Some(v),
                    _ => return Err(usage_of(&["work", "deliver"])),
                }
            }
            work::deliver_or_answer(&p, id, note, unchanged, &by)?;
            print_json("cpt.work-deliver/1", &json!({"work":id,"status":"delivered"}));
        }
        ["review", id, "--auto"] => {
            if env_session.is_some() || under_a_session() {
                return Err(CptError::people_only("a session cannot decide its own work"));
            }
            let state = state_folder()?;
            let policy = cpt::autonomy::load(&config_folder()?)?;
            let decision = cpt::handoff::review_delivered(&p, &state, &policy, id)?;
            let mut result = serde_json::to_value(work::show(&p, id)?).map_err(|e| e.to_string())?;
            result["decision"] = decision.clone();
            print_json("cpt.work/1", &result);
            if decision["as"] != "live" {
                cpt::diag::note("work.decision", &decision);
            }
            return Ok(ExitCode::SUCCESS);
        }
        ["rounds", id, args @ ..] => {
            let (mut more, mut reason) = (None, None);
            let mut it = args.iter();
            while let Some(a) = it.next() {
                let v = it.next().ok_or(format!("{a} needs a value"))?;
                match *a {
                    "--more" => more = Some(v.parse::<u32>().map_err(|_| "--more is a number of rounds")?),
                    "--reason" => reason = Some(*v),
                    _ => return Err(usage_of(&["work", "rounds"])),
                }
            }
            let (Some(more), Some(reason)) = (more, reason) else { return Err(usage_of(&["work", "rounds"])) };
            // What cannot be given is said before anybody decides: a rule's decision (and its
            // daily count) is not used on it.
            let w = work::show(&p, id)?;
            if let Some(why) = work::more_rounds_refused(&w, more, reason) {
                return Err(CptError::refused(why));
            }
            let subject = format!("{}:{id}", p.compartment);
            // A rule gives rounds only to work its reviewer still has concerns about.
            let wants = w.rework_note.is_some() || w.advice.as_ref().is_some_and(|a| a["verdict"] == "concerns");
            let a = cpt::autonomy::Ask {
                decision: "rework",
                compartment: p.compartment.as_str(),
                recipe: w.from.as_ref().and_then(|f| f.recipe.split('@').next()),
                subject: &subject,
                what: work::ROUNDS,
                advice: wants.then_some("concerns"),
                ..Default::default()
            };
            let (by, _) = person_or_rule("cpt work rounds", &a, env_session, &p.root, None)?;
            print_json("cpt.work/1", &serde_json::to_value(work::more_rounds(&p, id, more, reason, &by)?).map_err(|e| e.to_string())?);
        }
        ["review", id] => return review(&p, id, env_session),
        ["review", id, flags @ ..] => return review_given(&p, id, flags, env_session),
        ["retract", id, "--reason", reason @ ..] if !reason.is_empty() => {
            if env_session.is_some() || under_a_session() {
                return Err(CptError::people_only("cpt work retract is the operator's, outside cpt run"));
            }
            let moved = work::retract(&p, id, &reason.join(" "), &caller())?;
            print_json("cpt.work-retract/1", &json!({ "work": id, "moved": moved, "status": "delivered" }));
        }
        _ => return Err(usage_of(&["work", rest.first().copied().unwrap_or("")])),
    }
    Ok(ExitCode::SUCCESS)
}

fn observations(row: &mut serde_json::Value, p: &cpt::work::Place, w: &cpt::work::Work, budget: &mut cpt::work::input::Budget, conflict: bool) {
    if let Some(state) = budget.check(p, w) {
        row["input_state"] = json!(state);
    }
    if !w.input_history.is_empty() {
        row["input_history"] = json!(w.input_history);
    }
    if conflict {
        row["artifact_conflict"] = json!(true);
    }
}

/// `cpt work list` outside sessions: the works of every compartment (or one), with where
/// each stands: what waits for the person, for an agent, or for nobody.
pub(crate) fn work_list(args: &[&str], cwd: &Path) -> Result<ExitCode, CptError> {
    let mut planning = false;
    let (mut compartment, mut status, mut dir) = (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().copied().ok_or(format!("{a} needs a value"));
        match *a {
            "--compartment" => compartment = Some(cpt::CompartmentId::new(val()?)?),
            "--status" => status = Some(val()?),
            "--planning" => planning = true,
            w if !w.starts_with("--") && dir.is_none() => dir = Some(w),
            _ => return Err(usage_of(&["work", "list"])),
        }
    }
    let stands = cpt::work::Standing::ALL.map(cpt::work::Standing::word);
    if let Some(s) = status.filter(|s| !stands.contains(s)) {
        return Err(format!("--status is one of {}; not {s:?}", stands.join(", ")).into());
    }
    let root = root_of(dir, cwd)?;
    if compartment.is_none() && dir.is_none() {
        compartment = locate(cwd, cwd).ok().and_then(|r| r.location.compartment().cloned());
    }
    // The due works a recipe's `daily` keeps back. A policy that cannot be read (its tz
    // names the day) stops the handoffs and says so there: the list still shows the works.
    let waiting = state_dir().and_then(|s| cpt::handoff::waiting(&root, &s, compartment.as_ref()).ok());
    let mut items = Vec::new();
    let mut budget = cpt::work::input::Budget::list();
    for (c, dir) in cpt::run::compartments(&root)? {
        if compartment.as_ref().is_some_and(|o| o != &c) {
            continue;
        }
        let works = cpt::work::load(&root, &c)?;
        let conflicts = cpt::work::input::conflicts(&works);
        let place = cpt::work::Place { root: root.clone(), compartment: c.clone(), dir };
        let matters = if planning && works.values().any(|w| w.opened_by.starts_with("matter:")) { cpt::matter::load(&root, &c)? } else { Default::default() };
        // A usage limit of the compartment's agent: until then nothing is handed on by itself.
        let limited = cpt::handoff::limited_until(&works, cpt::clock::now_unix());
        for w in works.values() {
            let standing = w.standing();
            if status.is_some_and(|s| !standing.matches(s)) {
                continue;
            }
            let mut row = cpt::handoff::work_summary(w, waiting.as_deref().unwrap_or_default(), limited.as_deref());
            if matches!(w.status, cpt::work::Status::Open | cpt::work::Status::Delivered) {
                observations(&mut row, &place, w, &mut budget, conflicts.contains(w.id.as_str()));
            } else if !w.input_history.is_empty() {
                row["input_history"] = json!(w.input_history);
            }
            if planning {
                row["daily_wait_known"] = json!(waiting.is_some());
                row["checkpoint"] = json!(w.checkpoint);
                if !w.past_attempts.is_empty() {
                    row["past_attempts"] = json!(w.past_attempts);
                }
                row["reworks"] = json!(w.reworks);
                row["verdict_note"] = json!(w.verdict_note);
                row["last_review"] = json!(w.notes.iter().rev().find(|n| n.starts_with("verdict ")).map(|n| cpt_client::clip(n, 320)));
                row["rework_note"] = json!(w.rework_note.as_deref().map(|n| cpt_client::clip(n, 320)));
                let recipe = w.from.as_ref().and_then(|f| f.recipe.split('@').next());
                let process = w.opened_by.strip_prefix("matter:").and_then(|m| matters.get(m)).map(|v| v.process.as_str());
                row["hold_scopes"] = json!(cpt::handoff::work_scopes(&c, w, recipe, process));
            }
            row["id"] = json!(format!("{c}:{}", w.id));
            items.push(row);
        }
    }
    print_json("cpt.work-list/2", &json!(items));
    Ok(ExitCode::SUCCESS)
}

/// `cpt work run`: hand works to their agents.
pub(crate) fn work_run(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt work run starts agents; a session (CPT_SESSION is set) does not start others"));
    }
    let (mut compartment, mut role, mut limit, mut ids) = (None, None, 3usize, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().copied().ok_or(format!("{a} needs a value"));
        match *a {
            "--compartment" => compartment = Some(cpt::CompartmentId::new(val()?)?),
            "--role" => role = Some(val()?),
            "--limit" => limit = val()?.parse().map_err(|_| "--limit is a number")?,
            w if w.starts_with("--") => return Err(usage_of(&["work", "run"])),
            id => ids.push(id.to_owned()),
        }
    }
    let root = root_of(None, cwd)?;
    if compartment.is_none() {
        if let Ok(r) = locate(cwd, cwd) {
            compartment = r.location.compartment().cloned();
        }
    }
    if !ids.is_empty() && compartment.is_none() {
        return Err("name the works' compartment: --compartment <c>, or run it in its folder".into());
    }
    if role.is_some() && ids.is_empty() {
        return Err("--role is for the works named".into());
    }
    let state = state_folder()?;
    let pick = if ids.is_empty() { cpt::handoff::Pick::Due(limit) } else { cpt::handoff::Pick::These(&ids, role) };
    let ran = cpt::handoff::run(&root, &state, compartment.as_ref(), pick, &ask_agent(), &caller())?;
    let failed = ran.iter().filter(|r| !["delivered", "reviewed"].contains(&r.outcome)).count();
    print_json("cpt.work-run/1", &json!(ran));
    Ok(if failed > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

/// The person's review given whole (from the person's console): the questions' answers
/// and the verdict, without running the agent's checks.
pub(crate) fn review_given(p: &cpt::work::Place, id: &str, flags: &[&str], env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use cpt::work::{self, Criterion, Status, Verdict};
    people_only("cpt work review", env_session)?;
    let by = work::actor(true, None);
    let (mut verdict, mut note, mut answers) = (None, String::new(), Vec::new());
    let mut it = flags.iter();
    while let Some(f) = it.next() {
        let v = it.next().ok_or(format!("{f} needs a value"))?;
        match *f {
            "--verdict" => verdict = Some(*v),
            "--note" => note = (*v).to_owned(),
            "--answer" => {
                let (i, a) = v.split_once('=').ok_or("--answer <i>=yes|no")?;
                let i: usize = i.parse().map_err(|_| "--answer <i>=yes|no: i is the question's number")?;
                answers.push((i, a == "yes"));
            }
            _ => return Err(usage_of(&["work", "review"])),
        }
    }
    let v = match verdict {
        Some("accept") => Verdict::Accept,
        Some("rework") => Verdict::Rework,
        Some("reject") => Verdict::Reject,
        _ => return Err("--verdict accept, rework or reject".into()),
    };
    let w = &work::show(p, id)?;
    if w.status != Status::Delivered {
        return Err(format!("{id} is {:?}; only delivered work is reviewed", w.status).into());
    }
    for (i, yes) in answers {
        match w.criteria.get(i) {
            Some(Criterion::Ask(_)) => work::review_result(p, w, i, yes, &format!("answer: {}", if yes { "y" } else { "n" }), &by)?,
            _ => return Err(format!("--answer {i}: criterion {i} is not a question").into()),
        }
    }
    let out = work::review_verdict(p, w, v, &note, &by)?;
    let what = match v {
        Verdict::Accept => "accept",
        Verdict::Rework => "rework",
        Verdict::Reject => "reject",
    };
    if let Some(state) = state_dir() {
        reviewed(p, &state, id, what, &by)?;
    }
    print_json("cpt.work-review/1", &json!({ "work": id, "verdict": what, "accepted_into": out }));
    Ok(ExitCode::SUCCESS)
}

/// What follows the person's verdict: shadow rules agreed with it or not, and the queue's
/// question about the work is closed with it.
fn reviewed(p: &cpt::work::Place, state: &Path, id: &str, word: &str, by: &str) -> Result<(), CptError> {
    cpt::autonomy::person_decided(state, &["accept", "rework"], &format!("{}:{id}", p.compartment), word, by)?;
    told_queue(&p.root, state, &format!("work:{}:{id}", p.compartment), word, by);
    Ok(())
}

/// The person's review: artifacts and their origin, checks run after confirmation,
/// questions answered, then the verdict.
pub(crate) fn review(p: &cpt::work::Place, id: &str, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use cpt::work::{self, Criterion, Status, Verdict};
    if !person(env_session) {
        return Err(CptError::people_only("cpt work review is for a person at a terminal, outside cpt run"));
    }
    let by = work::actor(true, None);
    let works = work::load(&p.root, &p.compartment)?;
    let w = works.get(id).ok_or_else(|| CptError::not_found(format!("no work {id} in compartment '{}'", p.compartment)))?;
    if w.status != Status::Delivered {
        return Err(format!("{id} is {:?}; only delivered work is reviewed", w.status).into());
    }
    if work::input::conflicts(&works).contains(id) {
        cpt::diag::note("work.input", "another outstanding work targets the same output (advisory)");
    }
    for (stage, state) in &w.input_history {
        if *state != work::InputState::Same {
            cpt::diag::note("work.input", format!("input at {stage} compared with intake: {state:?} (advisory)"));
        }
    }
    if let Some(state) = work::input::observe(p, w) {
        cpt::diag::note("work.input", format!("input compared with intake: {state:?} (advisory)"));
    }
    eprintln!("{id} ({}) opened by {}\ngoal: {}", w.compartment, w.opened_by, w.goal);
    if let Some(f) = &w.from {
        let left = f.rounds.saturating_sub(w.handoffs);
        eprintln!(
            "recipe {}: round {} of {}{}",
            f.recipe,
            w.handoffs,
            f.rounds,
            if left == 0 { " — no round is left: rework will not hand it on again (cpt work rounds gives it more, or a person does it)" } else { "" }
        );
    }
    if let Some(r) = &w.rework_note {
        eprintln!("sent back last time: {r}");
    }
    if let Some(plan) = &w.plan {
        let steps: Vec<String> = plan["steps"]
            .as_array()
            .map(|a| a.iter().map(|s| format!("{} ({})", s["id"].as_str().unwrap_or("?"), s["role"].as_str().unwrap_or("?"))).collect())
            .unwrap_or_default();
        eprintln!("planned by {}: {}", plan["role"].as_str().unwrap_or("?"), steps.join(" → "));
        for s in &w.steps {
            let what = match s["event"].as_str() {
                Some("step") => format!(
                    "step {} by {}: {}{}",
                    s["step"].as_str().unwrap_or("?"),
                    s["role"].as_str().unwrap_or("?"),
                    s["outcome"].as_str().unwrap_or("?"),
                    if s["mode"] == "direct" { " (directed)" } else { "" }
                ),
                Some("direct") => "the plan failed: the orchestrator directed the team".to_owned(),
                _ => format!("planned again{}", s["error"].as_str().map(|e| format!(" (refused: {e})")).unwrap_or_default()),
            };
            eprintln!("  {what}");
        }
    }
    for n in &w.notes {
        eprintln!("  note: {n}");
    }
    if let Some(a) = &w.advice {
        let state = state_folder()?;
        eprintln!("advice of the reviewer (role {}): {}", a["role"].as_str().unwrap_or("?"), a["verdict"].as_str().unwrap_or("no verdict"));
        match cpt::work::advice_text(&state, &p.compartment, a) {
            Ok(t) => {
                for l in t.lines().take(40) {
                    eprintln!("  | {l}");
                }
            }
            Err(e) => eprintln!("  ({e})"),
        }
    }
    for (i, c) in w.criteria.iter().enumerate() {
        match c {
            Criterion::Artifact(path) => {
                let tags = cpt::origin::of_path(&p.root, path)?;
                eprintln!("[{i}] artifact {}", path.display());
                for t in &tags {
                    eprintln!("      contains information from '{}' (agreement '{}')", t.owner, t.agreement);
                }
            }
            Criterion::Check(cmd) => {
                // Shown so that nothing in it moves the cursor or hides a line of it.
                eprintln!("[{i}] check: {}", cpt::name::shown(cmd).replace('\n', "\n      | "));
                let boxed = check_command(&p.root, &p.dir, cmd);
                if let Err(why) = &boxed {
                    eprintln!("      (the agent wrote this command; no box here ({why}), so it runs with your rights)");
                }
                if ask("      run it in the compartment folder? [y/N] ")? == "y" {
                    let o = match boxed {
                        Ok(prepared) => {
                            if !prepared.hosts.is_empty() {
                                eprintln!("      (network: only {}, through the compartment's egress proxy, recorded)", prepared.hosts.join(", "));
                            }
                            prepared.output()
                        }
                        Err(_) => cpt::platform::shell(cmd).current_dir(&p.dir).output().map_err(|e| e.to_string()),
                    }?;
                    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                    eprintln!("{}      -> {}", text, if o.status.success() { "passed" } else { "failed" });
                    work::review_result(p, w, i, o.status.success(), &text, &by)?;
                }
            }
            Criterion::Ask(q) => {
                eprintln!("[{i}] question: {}", cpt::name::shown(q).replace('\n', "\n      | "));
                let a = ask("      satisfied? [y/N] ")?;
                work::review_result(p, w, i, a == "y", &format!("answer: {a}"), &by)?;
            }
        }
    }
    for g in work::artifact_gaps(&work::show(p, id)?) {
        eprintln!("  gap: {g}");
    }
    let v = match ask("verdict [accept/rework/reject]: ")?.as_str() {
        "accept" => Verdict::Accept,
        "rework" => Verdict::Rework,
        "reject" => Verdict::Reject,
        _ => {
            cpt::diag::note("work.review", "no verdict recorded");
            return Ok(ExitCode::from(1));
        }
    };
    let note = ask("note: ")?;
    let out = work::review_verdict(p, w, v, &note, &by)?;
    // What a rule in the shadow would have decided is now agreed with, or not.
    if let Some(state) = state_dir() {
        let what = match v {
            Verdict::Accept => "accept",
            Verdict::Rework => "rework",
            Verdict::Reject => "reject",
        };
        reviewed(p, &state, id, what, &by)?;
    }
    println!("{id}: {v:?}");
    for o in out {
        println!("  accepted into {}", o.display());
    }
    Ok(ExitCode::SUCCESS)
}

/// `cpt release`: for a person at a terminal, never for an agent.
pub(crate) fn release(file: &str, reason: &str, cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use std::io::IsTerminal;
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt release is for a person at a terminal, outside cpt run (CPT_SESSION is set, or an agent session started this)"));
    }
    let r = locate(Path::new(file), cwd)?;
    let Location::Compartment { label, root, .. } = &r.location else {
        return Err(format!("{} is not in a compartment", r.path.display()).into());
    };
    if under_a_session_for(Some(root)) {
        return Err(CptError::people_only("cpt release is for a person at a terminal, outside cpt run (CPT_SESSION is set, or an agent session started this)"));
    }
    let tags = cpt::origin::of_path(root, &r.path)?;
    if tags.is_empty() {
        return Err(format!("{} carries no tag; nothing to release", r.path.display()).into());
    }
    // Not at a terminal: the person's console (as asked there), or a rule of the person's
    // policy, after its keys read the file.
    if !std::io::stdin().is_terminal() {
        let owners: Vec<String> = tags.iter().map(|t| t.owner.to_string()).collect();
        let subject = r.path.display().to_string();
        let a = cpt::autonomy::Ask {
            decision: "release",
            compartment: label.compartment.as_str(),
            subject: &subject,
            what: "release",
            owners: owners.clone(),
            ..Default::default()
        };
        let task = key_task(&r.path, &format!("its tags are cleared: it is said to hold no information from {}", owners.join(", ")));
        let (by, _) = person_or_rule("cpt release", &a, env_session, root, Some((&label.compartment, task)))?;
        let released = cpt::origin::release(root, &r.path, &label.compartment, &by, reason)?;
        print_json("cpt.release/1", &json!({ "released": released, "path": r.path, "reviewer": by, "reason": reason }));
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!("{} ({}) is tagged as holding:", r.path.display(), label.compartment);
    for s in &tags {
        eprintln!("  - information from '{}' under agreement '{}'", s.owner, s.agreement);
    }
    eprintln!("Release it only if you have read it and none of that is in it.");
    eprintln!("Any later change to the file brings the tags back.");
    eprint!("Type 'release' to confirm: ");
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
    if answer.trim() != "release" {
        cpt::diag::note("work.release", "not released");
        return Ok(ExitCode::from(1));
    }
    let reviewer = cpt_client::env::operator_name();
    if let Some(state) = state_dir() {
        cpt::autonomy::person_decided(&state, &["release"], &r.path.display().to_string(), "release", &reviewer)?;
    }
    let released = cpt::origin::release(root, &r.path, &label.compartment, &reviewer, reason)?;
    print_json("cpt.release/1", &json!({ "released": released, "path": r.path, "reviewer": reviewer, "reason": reason }));
    Ok(ExitCode::SUCCESS)
}
