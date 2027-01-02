use crate::*;

/// `cpt loop`: programs the OS runs again and again for a compartment (cpt::loops).
pub(crate) fn loop_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err("cpt loop runs programs outside the sessions: run it outside cpt run".into());
    }
    let usage = || usage_of(&[["loop"].as_slice(), rest].concat());
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    let config = config_folder()?;
    let loops = cpt::loops::read(&config)?;
    let find = |name: &str| {
        loops.iter().find(|l| l.name == name).cloned().ok_or_else(|| CptError::from(format!("no loop {name:?} in {}", config.join(cpt::loops::FILE).display())))
    };
    let now = cpt::clock::now_unix();
    // Existing repair clients inspect and reinstall an already registered job by member.
    // Resolve it to the same OS key, with the group's own schedule authorization.
    let alias;
    let rest = if let ["schedule", member, action @ ("show" | "install")] = rest {
        let l = find(member)?;
        alias = l.group;
        match &alias {
            Some((g, _)) if cpt::loops::record_kept(&state, member)?.schedule_group.as_ref() == Some(g) => &["group", g.as_str(), "schedule", *action][..],
            _ => rest,
        }
    } else {
        rest
    };
    let group = match rest {
        ["group", name, ..] => Some(*name),
        _ => None,
    };
    let mut members = Vec::new();
    if let Some(name) = group {
        for l in &loops {
            if let Some((g, index)) = &l.group {
                if g == name {
                    members.push((*index, l));
                }
            }
        }
        members.sort_by_key(|(index, _)| *index);
        if members.is_empty() {
            return Err(format!("no loop group {name:?} in loops.toml").into());
        }
    }
    let members: Vec<_> = members.into_iter().map(|(_, l)| l).collect();
    let suffix = &cpt::audit::sha256_hex(root.to_string_lossy().as_bytes())[..8];
    let group_key = |name: &str| format!("loopgroup-{name}-{suffix}");
    let group_log = |name: &str| state.join("loops").join(format!("_group-{name}.log"));
    match rest {
        [] | ["list"] | ["status"] => {
            let items: Vec<_> = loops.iter().map(|l| cpt::loops::status(&state, l, now)).collect();
            let stalled = items.iter().any(|i| !i["stalled"].is_null());
            let late = cpt::loops::watch_late(&state, &loops, now);
            if let Some(why) = &late {
                cpt::diag::warn("loop.watch", why);
            }
            print_json("cpt.loops/1", &json!({ "items": items, "watch": watch_view(&state, late.as_deref()) }));
            Ok(if (stalled || late.is_some()) && rest == ["status"] { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["watch"] => {
            rotate_job_log(&watch_key(&state), &state.join("loops").join("_watch.log"));
            let v = cpt::loops::watch(&state, &config, now)?;
            print_run("cpt.loop-watch/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["watch", "schedule", action @ ..] => {
            let action = schedule_action(action).ok_or_else(usage)?;
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            let shown = watch_schedule(action, &program, &root, &state, env_session)?;
            match (action, shown) {
                ("export", Some(v)) => print_json("cpt.schedule-job/1", &v),
                ("show", Some(v)) => print_json("cpt.loop-schedule/1", &v),
                ("install", _) => cpt::loops::mark_watch_installed(&state, Some(now))?,
                _ => cpt::loops::mark_watch_installed(&state, None)?,
            }
            Ok(ExitCode::SUCCESS)
        }
        ["group", name, "status"] => {
            let mut items = Vec::new();
            let late = cpt::loops::watch_late(&state, &loops, now);
            let mut ok = late.is_none();
            for l in &members {
                let mut item = cpt::loops::status(&state, l, now);
                let age = item["record"]["ok_at"].as_i64().map(|at| now.saturating_sub(at).max(0));
                let stale = age.is_none_or(|seconds| seconds > l.stall_after);
                item["age_minutes"] = json!(age.map(|seconds| seconds / 60));
                item["stale"] = json!(stale);
                ok &= !stale && item["stalled"].is_null();
                items.push(item);
            }
            print_json("cpt.loops/1", &json!({"group":name,"ok":ok,"items":items,"watch":watch_view(&state,late.as_deref())}));
            Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["status", name] => {
            let v = cpt::loops::status(&state, &find(name)?, now);
            let stalled = !v["stalled"].is_null();
            // The watch is what tells this loop's stall too: its lateness counts here as well.
            let late = cpt::loops::watch_late(&state, &loops, now);
            if let Some(why) = &late {
                cpt::diag::warn("loop.watch", why);
            }
            print_json("cpt.loops/1", &json!({ "items": [v], "watch": watch_view(&state, late.as_deref()) }));
            Ok(if stalled || late.is_some() { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["run", name] | ["group", name, "run"] => {
            cpt::interrupt::listen();
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let at = cpt::clock::rfc3339(now);
            let v = if group.is_some() {
                let Some(_guard) = cpt::loops::group_lock(&state, name)? else {
                    print_run("cpt.loop-run/1", &json!({"at":at,"run":{"name":name,"skipped":"group already running"},"informed":[]}));
                    return Ok(ExitCode::SUCCESS);
                };
                check_ownership(&state, &members, group)?;
                rotate_job_log(&group_key(name), &group_log(name));
                let mut results = Vec::new();
                for l in &members {
                    if cpt::interrupt::by().is_some() {
                        break;
                    }
                    results.push(cpt::loops::run(&root, &state, l, &exe)?);
                }
                let failed = results.len() != members.len() || results.iter().any(|r| !r["error"].is_null());
                json!({"name":name,"members":results,"error":failed.then_some("group failed or interrupted")})
            } else {
                let l = find(name)?;
                if let Some((g, _)) = &l.group {
                    return Err(format!("loop {name} belongs to group {g}: use cpt loop group {g} run").into());
                }
                check_ownership(&state, &[&l], None)?;
                rotate_log_at(&cpt::loops::log_of(&state, &l.name, &cpt::loops::record(&state, &l.name)));
                cpt::loops::run(&root, &state, &l, &exe)?
            };
            // Each run also looks after the others: one that stopped is told to the person.
            // Telling can fail (the queue cannot be written): said here, not taken for no stall.
            let (informed, inform_error) = match cpt::loops::inform_stalled(&state, &config, cpt::clock::now_unix()) {
                Ok(told) => (told, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let failed = v.get("error").is_some_and(|e| !e.is_null());
            let mut out = json!({ "at": at, "run": v, "informed": informed });
            if let Some(e) = inform_error {
                cpt::diag::warn("loop.watch", format!("the stalled loops could not be told to the person: {e}"));
                out["inform_error"] = json!(e);
            }
            print_run("cpt.loop-run/1", &out);
            Ok(if failed { ExitCode::from(if group.is_some() { 2 } else { 1 }) } else { ExitCode::SUCCESS })
        }
        ["schedule", name, action @ ..] | ["group", name, "schedule", action @ ..] => {
            let action = schedule_action(action).ok_or_else(usage)?;
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            let single;
            let (targets, key, args, log) = if group.is_some() {
                (members, group_key(name), vec!["loop".to_owned(), "group".to_owned(), name.to_string(), "run".to_owned()], group_log(name))
            } else {
                single = find(name)?;
                if let Some((g, _)) = &single.group {
                    if action != "remove" {
                        return Err(format!("use cpt loop group {g} schedule {action}").into());
                    }
                }
                (
                    vec![&single],
                    format!("loop-{name}-{suffix}"),
                    vec!["loop".to_owned(), "run".to_owned(), name.to_string()],
                    state.join("loops").join(format!("{name}.log")),
                )
            };
            let _guard = if matches!(action, "install" | "remove") {
                let dir = state.join("loops");
                cpt::platform::create_private_dir(&dir).map_err(cpt_client::files::failed("create", &dir))?;
                Some(cpt::platform::lock_file(&dir.join(".schedule.lock"))?)
            } else {
                None
            };
            if action != "show" {
                check_ownership(&state, &targets, group)?;
            }
            // A group's run holds the group's lock from its first member to its last.
            let idle = || match group {
                Some(g) => Ok(cpt::loops::group_lock(&state, g)?.map(|l| vec![l])),
                None => cpt::loops::lock_all(&state, &[targets[0].clone()], &[]),
            };
            let os = OsJob {
                key: &key,
                program: &program,
                args: &args,
                every: targets[0].every as u64,
                idle: &idle,
                log: &log,
                workdir: &root,
                script_dir: &state.join("loops"),
            };
            let shown = os_schedule(action, &os, &root, &state, env_session, "cpt loop", "loop", &format!("cpt {}", args.join(" ")))?;
            match (action, shown) {
                ("export", Some(v)) => print_json("cpt.schedule-job/1", &v),
                ("show", Some(v)) => print_json("cpt.loop-schedule/1", &v),
                ("install", _) => {
                    // Where the OS job writes (not always <state>: launchd cannot reach an
                    // external disk), kept for the status and for a stall's inform.
                    let home = cpt_client::env::home().ok_or("HOME is not set")?;
                    let job = cpt::platform::Job { key: &key, program: &program, args: &args, env: &[], every: os.every, log: &log, workdir: &root };
                    let log = cpt::platform::schedule_log(cpt::platform::Os::host(), &job, &home);
                    for l in targets {
                        cpt::loops::set_schedule(&state, &l.name, group, Some((now, &log)))?;
                    }
                    // A loop alone cannot tell that it stopped: its first schedule brings
                    // the watch with it (one OS job for every loop). The loop stands even if
                    // the watch cannot be installed now (another decision: a rule for this
                    // loop's schedule may not cover it); cpt loop status says so.
                    if cpt::loops::watch_record(&state).installed_at.is_none() {
                        match watch_schedule("install", &program, &root, &state, env_session) {
                            Ok(_) => cpt::loops::mark_watch_installed(&state, Some(now))?,
                            Err(e) => cpt::diag::warn(
                                "loop.watch",
                                format!("the loop is scheduled, but its watch is not ({e}); cpt loop watch schedule install puts it in place"),
                            ),
                        }
                    }
                }
                _ => {
                    for l in targets {
                        cpt::loops::set_schedule(&state, &l.name, group, None)?;
                    }
                    // The last scheduled loop gone: its watch goes too (nothing left to watch).
                    let others = loops.iter().any(|o| cpt::loops::record(&state, &o.name).installed_at.is_some());
                    if !others && cpt::loops::watch_record(&state).installed_at.is_some() {
                        match watch_schedule("remove", &program, &root, &state, env_session) {
                            Ok(_) => cpt::loops::mark_watch_installed(&state, None)?,
                            Err(e) => cpt::diag::warn(
                                "loop.watch",
                                format!("no loop is scheduled now, but its watch could not be removed ({e}); cpt loop watch schedule remove"),
                            ),
                        }
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage()),
    }
}

fn check_ownership(state: &Path, targets: &[&cpt::loops::Loop], group: Option<&str>) -> Result<(), CptError> {
    for l in targets {
        let record = cpt::loops::record_kept(state, &l.name)?;
        if record.installed_at.is_some() && record.schedule_group.as_deref() != group {
            let old = match record.schedule_group {
                Some(g) => format!("group {g} schedule"),
                None => format!("schedule {}", l.name),
            };
            return Err(format!("loop {} already scheduled: remove its previous job first (cpt loop {old} remove)", l.name).into());
        }
    }
    Ok(())
}

fn schedule_action(action: &[&str]) -> Option<&'static str> {
    match action {
        [] | ["show"] => Some("show"),
        ["export"] => Some("export"),
        ["install"] => Some("install"),
        ["remove"] => Some("remove"),
        _ => None,
    }
}

/// The watch's OS job: `cpt loop watch` every [`cpt::loops::WATCH_EVERY`].
fn watch_schedule(action: &str, program: &Path, root: &Path, state: &Path, env_session: Option<&str>) -> Result<Option<serde_json::Value>, CptError> {
    // One watch per state folder (its record is there), under a name no loop's job can take
    // (a loop's is loop-<name>-…).
    let key = watch_key(state);
    let args = vec!["loop".to_owned(), "watch".to_owned()];
    let log = state.join("loops").join("_watch.log");
    let os = OsJob {
        key: &key,
        program,
        args: &args,
        every: cpt::loops::WATCH_EVERY as u64,
        idle: &|| Ok(Some(Vec::new())),
        log: &log,
        workdir: root,
        script_dir: &state.join("loops"),
    };
    os_schedule(action, &os, root, state, env_session, "cpt loop", "loop", "cpt loop watch")
}

/// The name of the watch's OS job: one per state folder.
fn watch_key(state: &Path) -> String {
    format!("loopwatch-{}", &cpt::audit::sha256_hex(state.to_string_lossy().as_bytes())[..8])
}

/// The watch's standing for `cpt loop status`.
fn watch_view(state: &Path, late: Option<&str>) -> serde_json::Value {
    let w = cpt::loops::watch_record(state);
    json!({ "every_seconds": cpt::loops::WATCH_EVERY, "installed_at": w.installed_at, "last_at": w.last_at, "late": late })
}
