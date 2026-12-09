use crate::*;

/// `cpt loop`: programs the OS runs again and again for a compartment (cpt::loops).
pub(crate) fn loop_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err("cpt loop runs programs outside the sessions: run it outside cpt run".into());
    }
    let usage = || usage_of(&[["loop"].as_slice(), rest].concat());
    let root = root_of(None, cwd)?;
    let state = state_dir().ok_or("HOME is not set")?;
    let config = config_dir().ok_or("HOME is not set")?;
    let loops = cpt::loops::read(&config)?;
    let find = |name: &str| loops.iter().find(|l| l.name == name).cloned().ok_or_else(|| CptError::from(format!("no loop {name:?} in {}", config.join(cpt::loops::FILE).display())));
    let now = cpt::clock::now_unix();
    match rest {
        [] | ["list"] | ["status"] => {
            let items: Vec<_> = loops.iter().map(|l| cpt::loops::status(&state, l, now)).collect();
            let stalled = items.iter().any(|i| !i["stalled"].is_null());
            print_json("cpt.loops/1", &json!({ "items": items }));
            Ok(if stalled && rest == ["status"] { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["status", name] => {
            let v = cpt::loops::status(&state, &find(name)?, now);
            let stalled = !v["stalled"].is_null();
            print_json("cpt.loops/1", &json!({ "items": [v] }));
            Ok(if stalled { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["run", name] => {
            let l = find(name)?;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let v = cpt::loops::run(&root, &state, &l, &exe)?;
            // Each run also looks after the others: one that stopped is told to the person.
            let informed = cpt::loops::inform_stalled(&state, &config, cpt::clock::now_unix()).unwrap_or_default();
            let failed = v.get("error").is_some_and(|e| !e.is_null());
            print_json("cpt.loop-run/1", &json!({ "run": v, "informed": informed }));
            Ok(if failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        ["schedule", name, action @ ..] => {
            let action = match action {
                [] | ["show"] => "show",
                ["install"] => "install",
                ["remove"] => "remove",
                _ => return Err(usage()),
            };
            let l = find(name)?;
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            let key = format!("loop-{}-{}", l.name, &cpt::audit::sha256_hex(root.to_string_lossy().as_bytes())[..8]);
            let args = vec!["loop".to_owned(), "run".to_owned(), l.name.clone()];
            let log = state.join("loops").join(format!("{}.log", l.name));
            let os = OsJob { key: &key, program: &program, args: &args, every: l.every as u64, log: &log, workdir: &root, script_dir: &state.join("loops") };
            let shown = os_schedule(action, &os, &root, &state, env_session, "cpt loop", "loop", &format!("cpt loop run {}", l.name))?;
            match (action, shown) {
                ("show", Some(v)) => print_json("cpt.loop-schedule/1", &v),
                ("install", _) => cpt::loops::mark_installed(&state, &l.name, Some(now))?,
                _ => cpt::loops::mark_installed(&state, &l.name, None)?,
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage()),
    }
}
