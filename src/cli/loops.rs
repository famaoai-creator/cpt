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
        ["run", name] => {
            let l = find(name)?;
            // The OS job only appends to the loop's log: past its size it is moved aside
            // before this run writes its line (and its program anything).
            rotate_log_at(&cpt::loops::log_of(&state, &l.name, &cpt::loops::record(&state, &l.name)));
            // A signal from here on stops the loop's program as at its timeout, and the run is
            // recorded (exit 130).
            cpt::interrupt::listen();
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            // When this run began: the OS job only appends what is printed to the loop's log,
            // which says no time of its own. The run's id is in `run.id`.
            let at = cpt::clock::rfc3339(cpt::clock::now_unix());
            let v = cpt::loops::run(&root, &state, &l, &exe)?;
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
            Ok(if failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["schedule", name, action @ ..] => {
            let action = schedule_action(action).ok_or_else(usage)?;
            let l = find(name)?;
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            let key = format!("loop-{}-{}", l.name, &cpt::audit::sha256_hex(root.to_string_lossy().as_bytes())[..8]);
            let args = vec!["loop".to_owned(), "run".to_owned(), l.name.clone()];
            let log = state.join("loops").join(format!("{}.log", l.name));
            let os = OsJob { key: &key, program: &program, args: &args, every: l.every as u64, log: &log, workdir: &root, script_dir: &state.join("loops") };
            let shown = os_schedule(action, &os, &root, &state, env_session, "cpt loop", "loop", &format!("cpt loop run {}", l.name))?;
            match (action, shown) {
                ("export", Some(v)) => print_json("cpt.schedule-job/1", &v),
                ("show", Some(v)) => print_json("cpt.loop-schedule/1", &v),
                ("install", _) => {
                    cpt::loops::mark_installed(&state, &l.name, Some(now))?;
                    // Where the OS job writes (not always <state>: launchd cannot reach an
                    // external disk), kept for the status and for a stall's inform.
                    let home = cpt_client::env::home().ok_or("HOME is not set")?;
                    let job = cpt::platform::Job { key: &key, program: &program, args: &args, env: &[], every: l.every as u64, log: &log, workdir: &root };
                    cpt::loops::mark_log(&state, &l.name, Some(&cpt::platform::schedule_log(cpt::platform::Os::host(), &job, &home)))?;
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
                    cpt::loops::mark_installed(&state, &l.name, None)?;
                    cpt::loops::mark_log(&state, &l.name, None)?;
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
    let os = OsJob { key: &key, program, args: &args, every: cpt::loops::WATCH_EVERY as u64, log: &log, workdir: root, script_dir: &state.join("loops") };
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
