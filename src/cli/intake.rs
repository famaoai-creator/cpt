//! `cpt focus`, `cpt device` and `cpt intake`: what comes in.

use crate::*;
use std::fs;

/// `cpt focus [<compartment> | --clear]`: the compartment the person works for now; window
/// captures go there.
pub(crate) fn focus_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err("cpt focus is the person's: it says where the person's screen goes; run it outside cpt run".into());
    }
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    let now = cpt::clock::now_unix();
    let set = |c: &str, secs: i64| -> Result<(), String> {
        let id = cpt::CompartmentId::new(c)?;
        cpt::intake::set_focus(&root, &state, Some(&id), now, secs, &caller()).map_err(|e| {
            let names: Vec<String> =
                cpt::intake::compartments(&root).unwrap_or_default().into_iter().filter(|x| !x.label.personal).map(|x| x.id.to_string()).collect();
            format!("{e} (compartments: {})", names.join(", "))
        })
    };
    match rest {
        [] => {}
        ["--clear"] => cpt::intake::set_focus(&root, &state, None, now, cpt::intake::FOCUS_DEFAULT, &caller())?,
        [c] if !c.starts_with("--") => set(c, cpt::intake::FOCUS_DEFAULT)?,
        [c, "--for", d] | ["--for", d, c] if !c.starts_with("--") => set(c, cpt::intake::duration(d)?)?,
        _ => return Err(usage_of(&["focus"])),
    }
    let f = cpt::intake::focus(&state, &root, now);
    let until = f.as_ref().map(|f| cpt::clock::rfc3339(f.until));
    print_json("cpt.focus/1", &json!({ "focus": f, "until_at": until }));
    Ok(ExitCode::SUCCESS)
}

/// `cpt device`: the person's devices, collected in the personal compartment.
pub(crate) fn device_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    use cpt::platform::{Facts, Os};
    if env_session.is_some() {
        return Err("a session does not use the person's devices directly; run cpt device outside cpt run".into());
    }
    let os = Os::host();
    let seams = cpt::seam::Config::load(config_dir().as_deref())?;
    // Each device: the backend the seam picks here, and the others it could.
    let devices = || -> Vec<serde_json::Value> {
        let facts = Facts::host();
        let have = |p: &str| facts.find(p).is_some();
        let env = |e: &str| std::env::var_os(e).is_some_and(|v| !v.is_empty());
        seams
            .names()
            .map(|d| {
                let chosen = seams.choose(os, d, &have, &env);
                let candidates: Vec<serde_json::Value> = seams
                    .candidates(os, d)
                    .iter()
                    .map(|b| json!({ "backend": b.id, "builtin": b.builtin, "priority": b.priority, "missing": b.missing(&have, &env) }))
                    .collect();
                json!({
                    "device": d, "direction": if seams.outputs().any(|name| name == d) { "output" } else { "input" },
                    "available": chosen.is_ok(),
                    "backend": chosen.as_ref().ok().map(|b| b.id.clone()), "error": chosen.as_ref().err(),
                    "a_person_grants": chosen.as_ref().ok().and_then(|b| b.grant.clone()),
                    "candidates": candidates,
                })
            })
            .collect()
    };
    match rest {
        ["list"] | [] => print_json("cpt.devices/1", &json!(devices())),
        ["status", dir @ ..] if dir.len() <= 1 => {
            let root = root_of(dir.first().copied(), cwd)?;
            let state = state_folder()?;
            let all = cpt::intake::compartments(&root)?;
            let personal: Vec<String> = all.iter().filter(|c| c.label.personal).map(|c| c.id.to_string()).collect();
            let sources: Vec<serde_json::Value> = cpt::intake::status(&root, &state, cpt::clock::now_unix())?
                .into_iter()
                .filter(|r| {
                    r["kind"] == "device"
                        || (r["kind"] == "routed" && personal.iter().any(|p| r["from"].as_str().is_some_and(|f| f.starts_with(&format!("{p}/")))))
                })
                .collect();
            let lent: Vec<serde_json::Value> = seams
                .outputs()
                .map(|d| {
                    let to: Vec<String> =
                        all.iter().filter(|c| c.label.personal).flat_map(|c| c.label.lend.get(d).cloned().unwrap_or_default()).map(|c| c.to_string()).collect();
                    let takes: Vec<String> = all.iter().filter(|c| c.label.devices.iter().any(|x| x == d)).map(|c| c.id.to_string()).collect();
                    json!({ "device": d, "lent_to": to, "taken_by": takes, "in_use_by": cpt::device::holder(&state, d) })
                })
                .collect();
            print_json(
                "cpt.device-status/1",
                &json!({ "personal": personal, "focus": cpt::intake::focus(&state, &root, cpt::clock::now_unix()), "sources": sources, "lent": lent, "camera_holder": cpt::device::holder(&state, "camera"), "devices": devices() }),
            );
        }
        ["doctor", which @ ..] => {
            // Each device once, into a private temporary place removed at once: whether the
            // system lets cpt use it (macOS gives the wallpaper alone when it does not).
            // The speaker, the microphone and the camera only when named.
            let which: Vec<&str> = if which.is_empty() { vec!["screen", "window"] } else { which.to_vec() };
            if let Some(d) = which.iter().find(|d| !seams.outputs().any(|name| name == **d) && seams.capture_ext(d).is_none()) {
                return Err(format!("{d:?} is not a device: {}", seams.names().filter(|name| *name != "app-window").collect::<Vec<_>>().join(", ")).into());
            }
            // The person, or for a program a live `capture` rule. A microphone or a camera, as in `cpt device capture`: only a
            // rule that names the personal compartment's source of that device.
            let root = root_of(None, cwd).unwrap_or_else(|_| cwd.to_path_buf());
            let personal =
                if person(env_session) { None } else { cpt::intake::compartments(&root).ok().and_then(|all| all.into_iter().find(|c| c.label.personal)) };
            for d in &which {
                let bystanders = seams.capture_ext(d).is_some() && cpt::intake::manual_device(d);
                let cid = personal.as_ref().map(|c| c.id.to_string()).unwrap_or_else(|| "*".into());
                let src = personal
                    .as_ref()
                    .and_then(|c| c.label.intake.iter().find(|(_, s)| s.device.as_deref() == Some(*d)).map(|(name, _)| format!("{cid}/{name}")));
                let subject = format!("doctor:{d}");
                let a = cpt::autonomy::Ask {
                    decision: "capture",
                    compartment: &cid,
                    source: src.as_deref(),
                    subject: &subject,
                    what: "doctor",
                    bystanders,
                    ..Default::default()
                };
                person_or_rule("cpt device doctor", &a, env_session, &root, None)?;
            }
            let state = state_dir();
            let mut out = Vec::new();
            for d in which {
                let r = match d {
                    _ if seams.outputs().any(|name| name == d) => {
                        cpt::device::deliver(&seams, d, "cpt", std::time::Duration::from_secs(30)).map(|()| json!({ "device": d, "ok": true }))
                    }
                    _ if seams.capture_ext(d).is_some() => (|| {
                        let _camera_lock = if d == "camera" {
                            if let Some(st) = &state {
                                Some(cpt::device::lock_with(st, "camera", "cpt device doctor camera")?)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        cpt::intake::capture_here(d, None, 1)
                            .map(|c| json!({ "device": d, "ok": true, "bytes": c.bytes.len(), "window": c.window.map(|w| json!({ "app": w.app })) }))
                    })(),
                    _ => return Err(format!("devices: {}", seams.names().filter(|name| *name != "app-window").collect::<Vec<_>>().join(", ")).into()),
                };
                let grant = seams.here(d).ok().and_then(|b| b.grant);
                out.push(
                    r.map(|mut v| {
                        v["backend"] = json!(seams.here(d).ok().map(|b| b.id));
                        v
                    })
                    .unwrap_or_else(|e| json!({ "device": d, "ok": false, "error": e, "a_person_grants": grant })),
                );
            }
            print_json(
                "cpt.device-doctor/1",
                &json!({ "devices": out, "note": "on macOS a capture without permission can show only the desktop or be silent: open one to see" }),
            );
        }
        ["capture", source, dir @ ..] if dir.len() <= 1 => {
            let root = root_of(dir.first().copied(), cwd)?;
            // The screen and a window may be any `capture` rule's; a microphone or a camera
            // hears and sees other people too, so only a rule that names this source starts them.
            let personal = cpt::intake::compartments(&root)?.into_iter().find(|c| c.label.personal && c.label.intake.contains_key(*source));
            let bystanders =
                personal.as_ref().and_then(|c| c.label.intake.get(*source)).and_then(|s| s.device.as_deref()).is_some_and(cpt::intake::manual_device);
            let cid = personal.map(|c| c.id.to_string()).unwrap_or_default();
            let src = format!("{cid}/{source}");
            let a = cpt::autonomy::Ask {
                decision: "capture",
                compartment: &cid,
                source: Some(&src),
                subject: &src,
                what: "capture",
                bystanders,
                ..Default::default()
            };
            person_or_rule("cpt device capture", &a, env_session, &root, None)?;
            let state = state_folder()?;
            let Some(_lock) = cpt::intake::lock(&state)? else {
                return Err("a cpt intake poll is running: try again when it ends".into());
            };
            let ctx = cpt::intake::Ctx { root: &root, state: &state, now: cpt::clock::now_unix(), force: true };
            let o = cpt::intake::capture_now(&ctx, source, &cpt::intake::SignIns)?;
            let ok = o.ok;
            print_json("cpt.device-capture/1", &json!(o));
            if !ok {
                return Ok(ExitCode::from(1));
            }
        }
        _ => return Err(usage_of(&["device"])),
    }
    Ok(ExitCode::SUCCESS)
}

/// `cpt intake`: what comes into the compartments from outside (see `cpt::intake`).
pub(crate) fn intake_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err("cpt intake writes compartments' inbox/ folders, which sessions do not: run it outside cpt run".into());
    }
    let usage = || usage_of(&[["intake"].as_slice(), rest].concat());
    if let ["dispatch", args @ ..] = rest {
        return dispatch_cmd(args, env_session, cwd);
    }
    if let ["scout", args @ ..] = rest {
        return scout_cmd(args, env_session, cwd);
    }
    if let ["triage", args @ ..] = rest {
        let root = root_of(None, cwd)?;
        let state = state_folder()?;
        match args {
            ["done", item] => print_json("cpt.intake-triage/1", &cpt::triage::done(&root, &state, item, &caller(), cpt::clock::now_unix())?),
            _ => {
                let (mut f, mut only) = (cpt::triage::Filter::Mine, None);
                let mut i = 0;
                while i < args.len() {
                    match args[i] {
                        "--compartment" => {
                            only = Some(cpt::CompartmentId::new(args.get(i + 1).ok_or_else(usage)?)?);
                            i += 1;
                        }
                        "list" => {}
                        w => f = cpt::triage::Filter::parse(w)?,
                    }
                    i += 1;
                }
                print_json("cpt.intake-triage/1", &json!(cpt::triage::list(&root, &state, only.as_ref(), f)?));
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if let ["put", c, source, args @ ..] = rest {
        // A program places an item in a compartment's drop source (cpt::intake::put).
        let (mut name, mut text) = (None, None);
        let mut i = 0;
        while i < args.len() {
            match (args[i], args.get(i + 1)) {
                ("--name", Some(v)) => name = Some(v.to_string()),
                ("--text", Some(v)) => text = Some(v.to_string()),
                ("--file", Some(v)) => {
                    let p = cwd.join(v);
                    if fs::metadata(&p).map_err(|e| format!("{v}: {e}"))?.len() > cpt::intake::PUT_BYTES as u64 {
                        return Err(format!("{v}: at most {} bytes", cpt::intake::PUT_BYTES).into());
                    }
                    text = Some(fs::read_to_string(&p).map_err(|e| format!("{v}: {e}"))?);
                }
                _ => return Err(usage_of(&["intake", "put"])),
            }
            i += 2;
        }
        let (Some(name), Some(text)) = (name, text) else { return Err(usage_of(&["intake", "put"])) };
        let root = root_of(None, cwd)?;
        let state = state_folder()?;
        let c = cpt::CompartmentId::new(c)?;
        print_json("cpt.intake-put/1", &cpt::intake::put(&root, &state, &c, source, &name, &text, &caller())?);
        return Ok(ExitCode::SUCCESS);
    }
    // Options anywhere; at most one folder.
    let (mut words, mut dir, mut compartment, mut now_flag, mut tick, mut every) = (Vec::new(), None, None, false, None, None);
    let mut no_run = false;
    let mut i = 0;
    while i < rest.len() {
        match (rest[i], rest.get(i + 1)) {
            ("--compartment", Some(v)) => (compartment, i) = (Some(cpt::CompartmentId::new(v)?), i + 1),
            ("--tick", Some(v)) => (tick, i) = (Some(cpt::intake::duration(v)?), i + 1),
            ("--every", Some(v)) => (every, i) = (Some(cpt::intake::duration(v)?), i + 1),
            ("--now", _) => now_flag = true,
            ("--no-run", _) => no_run = true,
            (w, _) if w.starts_with("--") => return Err(usage()),
            ("export", _) if words.as_slice() == ["schedule"] && dir.is_none() => words.push("export"),
            (w, _) if ["status", "poll", "watch", "schedule", "show", "install", "remove"].contains(&w) && dir.is_none() => words.push(w),
            (w, _) if dir.is_none() => dir = Some(w),
            _ => return Err(usage()),
        }
        i += 1;
    }
    let root = root_of(dir, cwd)?;
    let state = state_folder()?;
    let now = cpt::clock::now_unix();
    // A poll, then the works that wait for their agents (recipes with run), unless --no-run.
    type Round = (Vec<cpt::intake::Outcome>, Vec<cpt::classify::Classified>, Vec<cpt::handoff::Ran>, Vec<cpt::handoff::Waiting>, serde_json::Value);
    let poll_once = |force: bool| -> Result<Round, String> {
        let out = {
            let Some(_lock) = cpt::intake::lock(&state)? else {
                return Err("another cpt intake poll is running (a watcher or a schedule): try again when it ends".into());
            };
            let ctx = cpt::intake::Ctx { root: &root, state: &state, now: cpt::clock::now_unix(), force };
            cpt::intake::poll(&ctx, compartment.as_ref(), &cpt::intake::SignIns)?
        };
        cpt::diag::debug(
            "intake.poll",
            format!(
                "polled {} source(s): {} landed, {} failed",
                out.len(),
                out.iter().map(|o| o.landed).sum::<usize>(),
                out.iter().filter(|o| o.error.is_some()).count()
            ),
        );
        // The poll's lock is let go first: agents take long, and the next poll (or a
        // capture) need not wait for them. Handoffs have their own lock per compartment.
        // The classifiers first: what they send on opens works that are handed on next.
        let failed = |e: String| cpt::classify::Classified {
            compartment: String::new(),
            source: String::new(),
            id: String::new(),
            outcome: "error",
            to: None,
            run: None,
            error: Some(e),
        };
        // What a filter kept back and a person let through goes on (no agent is asked).
        let mut classified = cpt::classify::release_held_for(&root, &state, compartment.as_ref()).unwrap_or_else(|e| vec![failed(e)]);
        if !no_run {
            // A dispatch rule's keys read the item where it came in, before it is sent on.
            let by_rule = |a: &cpt::autonomy::Ask, item: &Path| {
                let c = cpt::CompartmentId::new(a.compartment).ok()?;
                let task = key_task(item, &format!("it is sent on to the compartment '{}', as that compartment's own", a.what));
                by_rule("cpt intake dispatch", a, &root, Some((&c, task))).ok()
            };
            match cpt::classify::run_for(&root, &state, &ask_agent(), &caller(), cpt::clock::now_unix(), &by_rule, compartment.as_ref()) {
                Ok(c) => classified.extend(c),
                Err(e) => classified.push(failed(e)),
            }
        }
        // The scouts that are due propose next work from their records; a live dispatch rule
        // takes what it may (keys only for a reserved one: they read the proposal itself).
        let scouted = if no_run {
            json!([])
        } else {
            let take = |a: &cpt::autonomy::Ask, task: Option<String>| {
                let c = cpt::CompartmentId::new(a.compartment).ok()?;
                by_rule("cpt intake scout take", a, &root, task.map(|t| (&c, t))).ok()
            };
            match cpt::scout::run_for(&root, &state, &ask_agent(), &caller(), cpt::clock::now_unix(), &take, compartment.as_ref()) {
                Ok(s) => json!(s),
                Err(e) => json!([{ "outcome": "error", "error": e }]),
            }
        };
        let ran = if no_run {
            Vec::new()
        } else {
            match cpt::handoff::run(&root, &state, compartment.as_ref(), cpt::handoff::Pick::Due(3), &ask_agent(), &caller()) {
                Ok(r) => r,
                // What the poll did stands; the handoff's failure is one more outcome.
                Err(e) => vec![cpt::handoff::Ran::failed(e.message)],
            }
        };
        // What a recipe's daily limit keeps for the next day: said, so that nothing handed
        // has its reason. (A policy that cannot be read is the handoff's error above.)
        let waiting = if no_run { Vec::new() } else { cpt::handoff::waiting(&root, &state, compartment.as_ref()).unwrap_or_default() };
        Ok((out, classified, ran, waiting, scouted))
    };
    let autonomy_round = |no_run: bool| -> serde_json::Value {
        if no_run || compartment.is_some() {
            return serde_json::Value::Null;
        }
        // Checked again: the sources and agents of this round ran since its start.
        let tick = || autonomy_tick(&root, &cpt::ext::require(Some(&root), &config_folder()?, &state, person(env_session))?);
        tick().unwrap_or_else(|e| json!({ "error": e.message }))
    };
    match words.as_slice() {
        ["status"] | [] => print_json("cpt.intake-status/1", &json!(cpt::intake::status(&root, &state, now)?)),
        ["poll"] => {
            rotate_job_log(&poll_key(&root), &state.join("intake").join("poll.log"));
            // As in the watch below: a signal stops what the poll started (exit 130).
            cpt::interrupt::listen();
            let (out, classified, ran, waiting, scouted) = poll_once(now_flag)?;
            let autonomy = autonomy_round(no_run);
            let failures = [
                ("sources", out.iter().filter(|o| !o.ok).count()),
                ("classified", classified.iter().filter(|c| c.outcome == "error").count()),
                ("scouted", scouted.as_array().into_iter().flatten().filter(|s| s["outcome"] == "error").count()),
                ("handed", ran.iter().filter(|r| r.outcome == "error").count()),
                ("autonomy", usize::from(autonomy.get("error").is_some())),
            ];
            print_run(
                "cpt.intake-poll/1",
                &json!({ "at": cpt::clock::rfc3339(now), "sources": out, "classified": classified, "handed": ran, "waiting": waiting, "scouted": scouted, "autonomy": autonomy }),
            );
            if failures.iter().any(|(_, n)| *n > 0) {
                for (stage, n) in failures.into_iter().filter(|(_, n)| *n > 0) {
                    cpt::diag::warn("intake.stage", format!("{stage}: {n} failed. See the {stage} field in the poll result."));
                }
                return Ok(ExitCode::from(1));
            }
        }
        ["watch"] => {
            let tick = tick.unwrap_or_else(|| cpt::intake::tick(&root)).max(10);
            cpt::diag::note("intake.watch", format!("watching {} every {tick}s (Ctrl-C ends); each round is one JSON line", root.display()));
            // The operator's files are looked at again every round, not only at the start:
            // a watch runs on after them. Outside a terminal a round does not poll while
            // they wait for the person's accept (cpt ext accept; a `config` rule may accept
            // the files that do not declare limits or grants). At a terminal the person is
            // told once of each change and the watch goes on, as at any command's start.
            let at_terminal = person(env_session);
            let config = config_dir();
            let mut warned: Option<String> = None;
            // A signal from here on stops what a round started (the sources' programs and the
            // agents run in groups of their own, which the signal does not reach) as at its
            // time limit, and the watch ends with exit 130 instead of leaving them behind.
            cpt::interrupt::listen();
            loop {
                let gate = match &config {
                    Some(c) => cpt::ext::require(Some(&root), c, &state, at_terminal).map(|a| a.pending().cloned()).map_err(|e| e.to_string()),
                    None => Ok(None),
                };
                if let Ok(standing) = &gate {
                    if let Some(s) = watch_notice(&mut warned, standing.as_ref()) {
                        let what: Vec<String> = s
                            .added
                            .iter()
                            .map(|x| format!("{x} (new)"))
                            .chain(s.changed.iter().map(|x| format!("{x} (changed)")))
                            .chain(s.removed.iter().map(|x| format!("{x} (removed)")))
                            .collect();
                        cpt::diag::warn(
                            "ext.changed",
                            format!("the operator's files changed since you accepted them ({}): cpt ext accept when you have looked", what.join(", ")),
                        );
                    }
                }
                let line = match gate {
                    Err(e) => json!({ "schema": "cpt.intake-round/1", "at": cpt::clock::now_unix(), "skipped": e }),
                    Ok(_) => match poll_once(false) {
                        Ok((out, classified, ran, waiting, scouted)) => {
                            for s in scouted.as_array().into_iter().flatten().filter(|s| s["outcome"] == "error") {
                                cpt::diag::warn("intake.scout", format!("{} / scout: {}", s["compartment"].as_str().unwrap_or("intake"), s["error"]));
                            }
                            for c in &classified {
                                cpt::diag::CPT.compartment(c.compartment.as_str()).note(
                                    "intake.classified",
                                    format!(
                                        "{}/{} item {}: {}{}",
                                        c.compartment,
                                        c.source,
                                        c.id,
                                        c.outcome,
                                        c.to.as_deref().map(|t| format!(" → {t}")).unwrap_or_default()
                                    ),
                                );
                            }
                            for r in &ran {
                                cpt::diag::CPT.compartment(r.compartment.as_str()).note(
                                    "intake.handed",
                                    format!("{}/{} handed to {} ({}): {}", r.compartment, r.work, r.handed.role, r.handed.llm, r.outcome),
                                );
                            }
                            for o in out.iter().filter(|o| o.landed > 0 || o.error.is_some()) {
                                cpt::diag::CPT.compartment(o.compartment.as_str()).note(
                                    "intake.landed",
                                    format!(
                                        "{}/{}: {} landed, works {}{}",
                                        o.compartment,
                                        o.source,
                                        o.landed,
                                        if o.works.is_empty() { "none".into() } else { o.works.join(", ") },
                                        o.error.as_deref().map(|e| format!(" — failed: {e}")).unwrap_or_default()
                                    ),
                                );
                            }
                            json!({ "schema": "cpt.intake-round/1", "at": cpt::clock::now_unix(), "sources": out.into_iter().filter(|o| o.ran).collect::<Vec<_>>(), "classified": classified, "handed": ran, "waiting": waiting, "scouted": scouted, "autonomy": autonomy_round(no_run) })
                        }
                        Err(e) => json!({ "schema": "cpt.intake-round/1", "at": cpt::clock::now_unix(), "skipped": e }),
                    },
                };
                // A round a signal cut short is not said as a round: what it started was stopped.
                if cpt::interrupt::by().is_some() {
                    break;
                }
                println!("{line}");
                // In slices, so a signal ends the wait within one.
                let next = std::time::Instant::now() + std::time::Duration::from_secs(tick as u64);
                while std::time::Instant::now() < next && cpt::interrupt::by().is_none() {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                if cpt::interrupt::by().is_some() {
                    break;
                }
            }
        }
        ["schedule", action @ ..] => {
            let action = match action {
                [] | ["show"] => "show",
                ["export"] => "export",
                ["install"] => "install",
                ["remove"] => "remove",
                _ => return Err(usage()),
            };
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            let key = poll_key(&root);
            let args = vec!["intake".to_owned(), "poll".to_owned(), root.to_string_lossy().into_owned()];
            let log = state.join("intake").join("poll.log");
            let every = every.unwrap_or_else(|| cpt::intake::tick(&root)) as u64;
            let os = OsJob {
                key: &key,
                program: &program,
                args: &args,
                every,
                idle: &|| Ok(Some(Vec::new())),
                log: &log,
                workdir: &root,
                script_dir: &state.join("intake"),
            };
            if let Some(v) = os_schedule(action, &os, &root, &state, env_session, "cpt intake", "intake", "cpt intake poll")? {
                print_json(if action == "export" { "cpt.schedule-job/1" } else { "cpt.intake-schedule/1" }, &v);
            }
        }
        _ => return Err(usage()),
    }
    Ok(ExitCode::SUCCESS)
}

/// `cpt intake scout`: proposals of next work a compartment's scout made from its own records
/// (see `cpt::scout`); the person, or a live dispatch rule, takes or drops one.
fn scout_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    match args {
        [] | ["list"] => print_json("cpt.intake-scout/1", &json!(cpt::scout::list(&root, &state)?)),
        ["records", c] => {
            let c = cpt::CompartmentId::new(c)?;
            let comp = cpt::intake::compartments(&root)?
                .into_iter()
                .find(|x| x.id == c)
                .ok_or_else(|| CptError::not_found(format!("'{c}' is not an active compartment")))?;
            print_json("cpt.scout-records/1", &json!(cpt::scout::records(&root, &state, &comp)?));
        }
        [w @ ("take" | "drop"), c, id] => {
            let cid = cpt::CompartmentId::new(c)?;
            if *w == "take" && !person(env_session) {
                let rule =
                    |a: &cpt::autonomy::Ask, task: Option<String>| Ok(person_or_rule("cpt intake scout", a, env_session, &root, task.map(|t| (&cid, t)))?.0);
                print_json("cpt.intake-scout/1", &cpt::scout::take_by_rule(&root, &state, &cid, id, rule)?);
                return Ok(ExitCode::SUCCESS);
            }
            let (subject, src) = (cpt::scout::subject(&cid, id), cpt::scout::source(cid.as_str()));
            let a =
                cpt::autonomy::Ask { decision: "dispatch", compartment: cid.as_str(), source: Some(&src), subject: &subject, what: w, ..Default::default() };
            let (by, _) = person_or_rule("cpt intake scout", &a, env_session, &root, None)?;
            let d = if *w == "take" { cpt::scout::Decide::Take } else { cpt::scout::Decide::Drop };
            print_json("cpt.intake-scout/1", &cpt::scout::decide(&root, &state, &cid, id, d, &by)?);
        }
        _ => return Err(usage_of(&["intake", "scout"])),
    }
    Ok(ExitCode::SUCCESS)
}

/// The name of the OS job that polls the tree at `root`: one per tree.
fn poll_key(root: &Path) -> String {
    format!("intake-{}", &cpt::audit::sha256_hex(root.to_string_lossy().as_bytes())[..8])
}

/// The size past which the log of a command the OS runs again and again is moved aside, and
/// how many moved ones are kept: at most 32 MiB of output a job.
const JOB_LOG_BYTES: u64 = 8 << 20;
const JOB_LOGS_KEPT: usize = 3;

/// Before a command the OS runs again and again says anything: move its log aside once it
/// is over its size (the OS job only ever appends to it). `key` and `log` are the job's, as
/// its schedule was made with (`OsJob`): the OS may keep the log elsewhere than `log`.
/// A log that cannot be moved is said, and the run goes on.
pub(crate) fn rotate_job_log(key: &str, log: &Path) {
    let Some(home) = cpt_client::env::home() else { return };
    let job = cpt::platform::Job { key, program: Path::new(""), args: &[], env: &[], every: 0, log, workdir: Path::new("") };
    rotate_log_at(&cpt::platform::schedule_log(cpt::platform::Os::host(), &job, &home));
}

/// [`rotate_job_log`] for a log whose place is known (a loop's record keeps it).
pub(crate) fn rotate_log_at(log: &Path) {
    if let Err(e) = cpt_client::files::rotate(log, JOB_LOG_BYTES, JOB_LOGS_KEPT) {
        cpt::diag::warn("intake.log", format!("the log {} is over {} MiB and could not be moved aside: {e}", log.display(), JOB_LOG_BYTES >> 20));
    }
}

/// What a command the OS runs again and again answers: for a person at a terminal as every
/// command prints, else one line a run, so the job's log (to which the OS only appends) has
/// one JSON line for each run.
pub(crate) fn print_run(schema: &str, v: &serde_json::Value) {
    use std::io::IsTerminal;
    if std::io::stdout().is_terminal() {
        return print_json(schema, v);
    }
    let mut v = v.clone();
    if let Some(m) = v.as_object_mut() {
        m.entry("schema").or_insert_with(|| json!(schema));
    }
    println!("{v}");
}

pub(crate) type Idle<'a> = dyn Fn() -> Result<Option<Vec<cpt::platform::Locked>>, String> + 'a;

/// A command the OS runs every `every` seconds (see cpt::platform::schedule).
pub(crate) struct OsJob<'a> {
    pub key: &'a str,
    pub program: &'a Path,
    pub args: &'a [String],
    pub every: u64,
    /// The locks of the run it starts, or `None` while one is going: registering the job
    /// again would cut it where taking a job away ends its run.
    pub idle: &'a Idle<'a>,
    pub log: &'a Path,
    pub workdir: &'a Path,
    /// Where Windows keeps its script.
    pub script_dir: &'a Path,
}

/// Show (`Some`: what it would write and run), install or remove `job` in the OS's
/// scheduler. Installing and removing are the person's, or a rule's (decision `schedule`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn os_schedule(
    action: &str,
    job: &OsJob,
    root: &Path,
    state: &Path,
    env_session: Option<&str>,
    tool: &str,
    access: &str,
    runs: &str,
) -> Result<Option<serde_json::Value>, CptError> {
    // The scheduler starts it with almost nothing: PATH (to find codex and claude)
    // and where cpt keeps its state, config and secrets.
    let env: Vec<(String, String)> = ["PATH", "CPT_STATE_DIR", "CPT_CONFIG_DIR", "CPT_SECRET_BACKEND", "CPT_FILE_SECRETS"]
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
        .chain(std::iter::once(("CPT_STATE_DIR".to_owned(), state.to_string_lossy().into_owned())))
        .fold(Vec::new(), |mut acc, (k, v)| {
            if !acc.iter().any(|(a, _): &(String, String)| a == &k) {
                acc.push((k, v));
            }
            acc
        });
    if action == "export" {
        return Ok(Some(json!({
            "key": job.key, "program": job.program, "args": job.args, "working_directory": job.workdir,
            "environment": env.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
            "every_seconds": job.every.max(60), "log": job.log
        })));
    }
    let home = cpt_client::env::home().ok_or("HOME is not set")?;
    #[cfg(unix)]
    let uid = rustix::process::getuid().as_raw();
    #[cfg(not(unix))]
    let uid = 0;
    let every = job.every;
    let j = cpt::platform::Job { key: job.key, program: job.program, args: job.args, env: &env, every, log: job.log, workdir: job.workdir };
    // Where the OS job writes: not always job.log (launchd cannot reach an external disk).
    let log = cpt::platform::schedule_log(cpt::platform::Os::host(), &j, &home);
    let log = log.as_path();
    let sched = cpt::platform::schedule(cpt::platform::Os::host(), &j, &home, uid, job.script_dir)?;
    let inspect = || -> Result<bool, String> {
        let argv = sched.probe.argv();
        let output = scheduler_output(&argv)?;
        sched
            .probe
            .registered(output.status.code(), &String::from_utf8_lossy(&output.stdout), &String::from_utf8_lossy(&output.stderr))
            .ok_or_else(|| format!("{} could not confirm registration for {} ({}); check the user scheduler", argv[0], sched.name, output.status))
    };
    if action == "show" {
        let observed = inspect();
        let registration = match observed {
            Ok(true) => "installed",
            Ok(false) => "absent",
            Err(_) => "unknown",
        };
        let files: Vec<_> = sched.files.iter().map(|(p, t)| json!({ "path": p, "text": t })).collect();
        return Ok(Some(json!({ "name": sched.name, "every_seconds": every, "installed": observed == Ok(true),
            "registration": registration, "query_error": observed.err(), "files": files,
            "install": sched.install, "remove": sched.remove, "after_remove": sched.after_remove })));
    }
    if !matches!(action, "install" | "remove") {
        return Err(CptError::usage("expected show, export, install or remove"));
    }
    let ask = cpt::autonomy::Ask { decision: "schedule", compartment: "*", subject: &sched.name, what: action, ..Default::default() };
    person_or_rule(&format!("{tool} schedule {action}"), &ask, env_session, root, None)?;
    let apply = || -> Result<(), String> {
        let locks = state.join("schedule-locks");
        cpt::platform::create_private_dir(&locks).map_err(|e| format!("{}: {e}", locks.display()))?;
        let _lock = cpt::platform::lock_file(&locks.join(job.key))?;
        let installed = inspect()?;
        if installed {
            // The locks are let go before the job is put in place again: its first run starts
            // at once.
            let _idle = match action {
                "install" if sched.remove_ends_run => Some((job.idle)()?.ok_or_else(|| {
                    format!(
                        "a run of {} is going and would be cut: nothing was changed. Try again when it has ended, or remove the schedule first to end it",
                        sched.name
                    )
                })?),
                _ => None,
            };
            scheduler_run(&sched.remove)?;
            // launchd keeps the job until its run has ended, and refuses a new one until then.
            let end = std::time::Instant::now() + SCHEDULER_LETS_GO;
            while inspect()? && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        if action == "install" {
            // The log names compartments and works: the person's to read only.
            let logs = log.parent().expect("has a folder");
            for d in [state, logs] {
                cpt::platform::create_private_dir(d).map_err(|e| format!("{}: {e}", d.display()))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
                }
            }
            if !log.exists() {
                let mut o = std::fs::OpenOptions::new();
                o.create(true).append(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    o.mode(0o600);
                }
                o.open(log).map_err(|e| format!("{}: {e}", log.display()))?;
            }
            for (p, t) in &sched.files {
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
                }
                std::fs::write(p, t).map_err(|e| format!("{}: {e}", p.display()))?;
            }
            scheduler_run(&sched.install)?;
            if !inspect()? {
                return Err(format!("the scheduler did not register {}", sched.name));
            }
        } else {
            if installed && inspect()? {
                return Err(format!("the scheduler still lists {}; its files were kept", sched.name));
            }
            for (p, _) in &sched.files {
                match std::fs::remove_file(p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("{}: {e}", p.display())),
                }
            }
            scheduler_run(&sched.after_remove)?;
        }
        Ok(())
    };
    let outcome = apply();
    let mut event = json!({ "tool": tool, "access": access, "event": "schedule", "action": action,
        "name": sched.name, "ok": outcome.is_ok(), "every_seconds": every, "by": caller() });
    if let Err(reason) = &outcome {
        event["event"] = json!("schedule_failed");
        event["reason"] = json!(reason);
        event["next_action"] = json!("Check schedule show and the host scheduler, then retry.");
    }
    audit::append(root, &event)?;
    outcome?;
    if action == "install" {
        cpt::diag::note("intake.schedule", format!("{} runs {runs} every {every}s; its output goes to {}", sched.name, log.display()));
    } else {
        cpt::diag::note("intake.schedule", format!("removed {}", sched.name));
    }
    Ok(None)
}

/// How long a job taken away may stay with the OS's scheduler while its run ends (launchd
/// kills it 5 s after asking it to end).
const SCHEDULER_LETS_GO: std::time::Duration = std::time::Duration::from_secs(10);

fn scheduler_output(argv: &[String]) -> Result<std::process::Output, String> {
    let mut command = std::process::Command::new(cpt_client::platform::program_on_path(&argv[0])?);
    command.args(&argv[1..]).env("LC_ALL", "C");
    cpt::runtime::output_within(command, std::time::Duration::from_secs(30))
}

fn scheduler_run(commands: &[Vec<String>]) -> Result<(), String> {
    for argv in commands {
        let output = scheduler_output(argv)?;
        if !output.status.success() {
            return Err(format!("{} failed ({}); check the user scheduler", argv.join(" "), output.status));
        }
    }
    Ok(())
}

/// Each accepted round ends the previous warning, even if the same edit recurs.
fn watch_notice<'a>(warned: &mut Option<String>, standing: Option<&'a cpt::ext::Standing>) -> Option<&'a cpt::ext::Standing> {
    let Some(s) = standing else {
        *warned = None;
        return None;
    };
    if warned.as_ref() == Some(&s.fingerprint) {
        return None;
    }
    *warned = Some(s.fingerprint.clone());
    Some(s)
}

#[test]
fn terminal_watch_warns_again_on_a_new_edit_or_after_acceptance() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let state = dir.path().join("state");
    fs::create_dir(&config).unwrap();
    let file = config.join("connections.toml");
    let mut warned = None;
    let mut notice = || {
        let s = cpt::ext::require(None, &config, &state, true).unwrap();
        watch_notice(&mut warned, s.pending()).is_some()
    };
    fs::write(&file, "# baseline").unwrap();
    assert!(!notice());
    fs::write(&file, "# first").unwrap();
    assert!(notice());
    assert!(!notice());
    fs::write(&file, "# second").unwrap();
    assert!(notice());
    fs::write(&file, "# third").unwrap();
    cpt::ext::accept(None, &config, &state, "person:test").unwrap();
    assert!(!notice());
    fs::write(&file, "# second").unwrap();
    assert!(notice());
}

/// Show declared routes, never the contents, connector arguments or focus author.
pub(crate) fn input_flow(
    root: &Path,
    all: &[cpt::intake::Compartment],
    selected: Option<&cpt::intake::Compartment>,
    inactive_personal: bool,
) -> serde_json::Value {
    let personal: Vec<_> = all.iter().filter(|c| c.label.personal).map(|c| c.id.as_str()).collect();
    let focus = state_folder().ok().and_then(|state| cpt::intake::focus(&state, root, cpt::clock::now_unix()));
    let (stage, next) = match personal.as_slice() {
        _ if inactive_personal => ("inactive-personal", "An inactive label reserves the personal designation. Review its status before creating another."),
        [] if root.join("self").exists() || all.iter().any(|c| c.id.as_str() == "self") => {
            ("review-personal", "Review self/.label.toml before setting personal = true at the top level.")
        }
        [] => ("create-personal", "For personal devices: cpt new self --personal"),
        [_] if !all.iter().any(|c| c.label.personal && c.label.intake.values().any(|s| s.device.is_some())) => {
            ("add-device", "Run cpt device list and declare a manual device source in the personal label.")
        }
        [_] => ("inspect", "Check cpt device status and cpt intake status before capturing."),
        _ => ("conflict", "Review personal labels. Only one compartment should be personal."),
    };
    let focused = focus.as_ref().map(|f| &f.compartment);
    // Keep personal, focused and selected sources visible before unrelated inputs.
    let priority = |c: &cpt::intake::Compartment| {
        if c.label.personal {
            0
        } else if Some(&c.id) == focused {
            1
        } else if selected.is_some_and(|s| s.id == c.id) {
            2
        } else {
            3
        }
    };
    let mut rows = (0..4).flat_map(|i| all.iter().filter(move |c| priority(c) == i)).flat_map(|c| {
        c.label.intake.iter().map(move |(name, s)| {
            let (recipes, manual, recipes_truncated) = cpt::intake::recipe_modes(c, name, 16);
            let uses_focus = cpt::intake::device_uses_focus(s);
            let receiver = focused.filter(|_| uses_focus).and_then(|id| cpt::intake::receiver(all, id, &c.id, name)).map(|(_, n)| n);
            // Older labels can name an invalid or arbitrarily long source after the slash.
            // Only expose identifiers, never pull endpoints or malformed values.
            let upstream =
                s.from.as_deref().filter(|raw| s.kind == cpt::intake::Kind::Routed && raw.split_once('/').is_some_and(|(_, source)| cpt::name::ok(source)));
            json!({"compartment":c.id,"source":name,"kind":s.kind,"from":upstream,"device":s.device,
            "uses_focus":uses_focus,"focus_receiver":receiver,"recipes_truncated":recipes_truncated,"recipes":recipes,"manual_recipes":manual})
        })
    });
    let sources: Vec<_> = rows.by_ref().take(64).collect();
    json!({"stage":stage,"next":next,"personal":personal,"focus":focused,"focus_until":focus.as_ref().map(|f|f.until),
        "sources":sources,"truncated":rows.next().is_some()})
}
