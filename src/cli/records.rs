//! `cpt audit`, `cpt gate`, `cpt agreement` and `cpt hold`: the record, the gates and the safety stops.

use crate::*;

/// `cpt audit ...`.
pub(crate) fn audit_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["audit", "snapshot"] => {
            let root = find_root(&cwd);
            let compartments =
                if let Some(root) = &root { cpt::run::compartments(root)?.into_iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>() } else { Vec::new() };
            let audit_ok = root.as_ref().map(|r| audit::verify_snapshot(r).is_ok());
            let llms: Vec<_> = cpt::adapter::every(config_dir().as_deref())
                .into_iter()
                .filter(|a| cpt::adapter::program_path(&**a).is_some())
                .map(|a| a.describe().name)
                .collect();
            print_json(
                "cpt.audit-snapshot/1",
                &json!({
                    "managed_root": root,
                    "compartments": compartments,
                    "audit_ok": audit_ok,
                    "cpt_version": concat!("cpt ", env!("CARGO_PKG_VERSION")),
                    "llms_detected": llms,
                    "caller": {"session": env_session.is_some()}
                }),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["audit", "verify", "--against", place, rest @ ..] => {
            let root = root_of(rest.first().copied(), &cwd)?;
            let config = config_folder()?;
            let copy = cpt::backup::audit_folder(&config, place)?;
            let a = cpt::backup::audit_against(&root, &copy)?;
            print_json("cpt.audit-against/1", &serde_json::to_value(&a).map_err(|e| e.to_string())?);
            Ok(if a.matches == Some(true) { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["audit", "verify", rest @ ..] => {
            let root = root_of(rest.first().copied(), &cwd)?;
            match audit::verify(&root).and_then(|v| cpt::index::rebuild(&root).map(|d| (v, d))) {
                Ok((v, index_disagreed)) => {
                    if index_disagreed {
                        cpt::diag::warn("index.rebuilt", "the log's index disagreed with the log; rebuilt from the log");
                        audit::append(
                            &root,
                            &json!({ "tool": "cpt audit verify", "access": "note", "note": "the index of the audit log disagreed with the log and was rebuilt" }),
                        )?;
                    }
                    print_json(
                        "cpt.audit-verify/1",
                        &json!({ "schema": "cpt.audit-verify/1", "ok": true, "log": audit::log_path(&root), "lines": v.lines, "head": v.head,
                                        "sealed_segments": v.segments, "kept_segments": v.kept }),
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => {
                    print_json("cpt.audit-verify/1", &json!({ "schema": "cpt.audit-verify/1", "ok": false, "log": audit::log_path(&root), "error": e }));
                    Ok(ExitCode::from(1))
                }
            }
        }
        ["audit", "restore", place] => audit_restore_cmd(place, &cwd, env_session.as_deref()),
        ["audit", "stats", rest @ ..] => {
            let root = root_of(rest.first().copied(), &cwd)?;
            let mut v = cpt::index::stats(&root)?;
            v["schema"] = json!("cpt.audit-stats/1");
            print_json("cpt.audit-stats/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["audit", "seal", rest @ ..] => {
            let root = root_of(rest.first().copied(), &cwd)?;
            audit::verify_open(&root)?;
            match cpt::index::seal(&root, true)? {
                Some(s) => print_json("cpt.audit-seal/1", &json!({ "schema": "cpt.audit-seal/1", "sealed": s })),
                None => print_json("cpt.audit-seal/1", &json!({ "schema": "cpt.audit-seal/1", "sealed": null })),
            }
            Ok(ExitCode::SUCCESS)
        }
        ["audit", "prune", "--before", before, rest @ ..] => {
            let root = root_of(rest.first().copied(), &cwd)?;
            if !cpt::clock::is_date(before) {
                return Err(format!("--before takes a date YYYY-MM-DD, not {before:?}").into());
            }
            let age = cpt::clock::days_of(&cpt::clock::today(&root)?).zip(cpt::clock::days_of(before)).map(|(t, b)| (t - b).max(0) as u32);
            let a = cpt::autonomy::Ask { decision: "prune", compartment: "*", subject: before, what: "prune", age_days: age, ..Default::default() };
            let (by, rule) = person_or_rule("cpt audit prune", &a, env_session.as_deref(), &root, None)?;
            audit::verify(&root).map_err(|e| CptError::audit_log(format!("the log does not verify, so nothing is removed: {e}")))?;
            let seals = audit::seals(&root)?;
            let would: Vec<&audit::Seal> = seals.iter().filter(|s| s.to.as_str() < *before && audit::segment_path(&root, s).exists()).collect();
            if would.is_empty() {
                cpt::diag::note("audit.prune", format!("no sealed segment ends before {before}"));
                return Ok(ExitCode::SUCCESS);
            }
            cpt::diag::note("audit.prune", format!("{} sealed segment(s) of the audit log end before {before}:", would.len()));
            for s in &would {
                cpt::diag::note("audit.prune", format!("  {} ({} to {}, {} bytes)", s.file_name(), s.from, s.to, s.bytes));
            }
            cpt::diag::note("audit.prune", "their seals stay, and what the index holds (tags, launches, usage) is kept; their lines are gone");
            if !rule && ask("remove them? type the date to confirm: ")? != *before {
                cpt::diag::note("audit.prune", "nothing removed");
                return Ok(ExitCode::from(1));
            }
            let state = state_folder()?;
            let gone = cpt::judgment::prune_log(&root, &state, before, &by)?;
            print_json("cpt.audit-prune/1", &json!({ "schema": "cpt.audit-prune/1", "removed": gone }));
            Ok(ExitCode::SUCCESS)
        }
        ["audit", "follow", rest @ ..] => {
            let mut previous = None;
            let (mut from, mut dir, mut until_now, mut only, mut with_stdin) = (None, None, false, None, false);
            let mut it = rest.iter();
            while let Some(arg) = it.next() {
                match *arg {
                    "--from" => {
                        let v = it.next().ok_or("--from needs a line number")?;
                        from = Some(v.parse::<usize>().map_err(|_| format!("--from needs a line number (0 or more), not '{v}'"))?)
                    }
                    // A program that runs and ends (a tick): the lines there are now, then stop.
                    "--after-hash" => previous = Some(*it.next().ok_or("--after-hash needs the preceding hash")?),
                    "--until-now" => until_now = true,
                    // A program that keeps this running: it holds the other end, so that this
                    // ends with it however it ends (killed too).
                    "--until-stdin-closes" => with_stdin = true,
                    "--compartment" => only = Some(cpt::CompartmentId::new(it.next().ok_or("--compartment needs a name")?)?),
                    d if dir.is_none() => dir = Some(d),
                    other => return Err(CptError::usage(format!("unexpected argument {other:?}"))),
                }
            }
            let root = root_of(dir, &cwd)?;
            let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            if with_stdin {
                let closed = closed.clone();
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
                    closed.store(true, std::sync::atomic::Ordering::Release);
                });
            }
            let go_on = &mut |_| !until_now && !closed.load(std::sync::atomic::Ordering::Acquire);
            cpt::audit::follow_checked(&root, from, previous, only.as_ref(), &mut std::io::stdout(), go_on)?;
            Ok(ExitCode::SUCCESS)
        }
        ["audit", "denials", c, rest @ ..] => {
            let since = match rest {
                [] => None,
                ["--since", d] => Some(*d),
                _ => return Err(usage_of(&a)),
            };
            let root = root_of(None, &cwd)?;
            known_compartment(c, &cwd)?;
            print_json("cpt.audit-denials/1", &audit::denials(&root, &cpt::CompartmentId::new(c)?, since)?);
            Ok(ExitCode::SUCCESS)
        }
        ["audit", "show", rest @ ..] => {
            let (mut only, mut last, mut dir) = (audit::Only::default(), None, None);
            let mut it = rest.iter();
            let value = |flag: &str, what: &str, it: &mut std::slice::Iter<&str>| -> Result<String, CptError> {
                it.next().map(|v| (*v).to_owned()).ok_or_else(|| CptError::usage(format!("{flag} needs {what}")))
            };
            while let Some(arg) = it.next() {
                match *arg {
                    "--agreement" => only = only.agreement(&value("--agreement", "an id", &mut it)?),
                    "--compartment" => only = only.compartment(cpt::CompartmentId::new(&value("--compartment", "a name", &mut it)?)?),
                    "--run" => only = only.run(&value("--run", "a launch's id", &mut it)?)?,
                    "--tool" => only = only.tool(&value("--tool", "a tool's name", &mut it)?)?,
                    "--since" => only = only.since(&value("--since", "a date YYYY-MM-DD", &mut it)?)?,
                    "--denied" => only = only.denied(),
                    "-n" => {
                        let v = value("-n", "a number", &mut it)?;
                        last = Some(v.parse::<usize>().map_err(|_| CptError::usage(format!("-n needs a number of lines, not '{v}'")))?)
                    }
                    d if dir.is_none() && !d.starts_with('-') => dir = Some(d),
                    other => return Err(CptError::usage(format!("unexpected argument {other:?}"))),
                }
            }
            let root = root_of(dir, &cwd)?;
            // As `cpt audit follow` gives them: the line's number (from 1) and the event.
            audit::show(&root, &only, last, &mut |line| {
                let n = line["seq"].as_u64().map(|s| s + 1);
                println!("{}", json!({ "schema": "cpt.audit-show/1", "line": n, "event": line }));
                Ok(())
            })?;
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt gate ...`.
pub(crate) fn gate_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["gate", "check-command", expected] if cpt_client::is_sha256(expected) => {
            operator_program("cpt gate check-command", env_session.as_deref())?;
            let config = config_folder()?;
            let gate = cpt::gate::load(&config)?;
            cpt::gate::Gate::require_command(gate.as_ref(), expected)?;
            print_json("cpt.gate-command/1", &json!({"sha256":expected,"points":["launch","tool"]}));
            Ok(ExitCode::SUCCESS)
        }
        ["gate", "replay", rest @ ..] => {
            // Reading the log and judging it is a person's work, not a session's.
            operator_program("cpt gate replay", env_session.as_deref())?;
            let config = config_folder()?;
            let mut cedar_file: Option<String> = None;
            let mut since: Option<i64> = None;
            let mut rest = rest;
            loop {
                match rest {
                    ["--cedar", f, tail @ ..] => {
                        cedar_file = Some((*f).to_owned());
                        rest = tail;
                    }
                    ["--since", d, tail @ ..] => {
                        since = Some(d.parse::<i64>().map_err(|_| format!("--since takes a number of days, not {d:?}"))?);
                        rest = tail;
                    }
                    [] => break,
                    _ => return Err(CptError::usage("usage: cpt gate replay [--cedar <file>] [--since <days>]")),
                }
            }
            let cedar = match &cedar_file {
                Some(f) => std::fs::read_to_string(f).map_err(|e| format!("cannot read {f}: {e}"))?,
                None => match std::fs::read_to_string(config.join(cpt::gate::CEDAR_FILE)) {
                    Ok(t) => t,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(format!("no gate.cedar in {} and no --cedar given", config.display()).into())
                    }
                    Err(e) => return Err(format!("cannot read gate.cedar: {e}").into()),
                },
            };
            let root = root_of(None, &cwd)?;
            let report = cpt::gate::replay(&root, &cedar, since)?;
            print_json("cpt.gate-replay/1", &report);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt agreement ...`.
pub(crate) fn agreement_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["agreement", "holdings", id] => {
            if env_session.is_some() {
                return Err("cpt agreement holdings lists across compartments; run it outside cpt run".into());
            }
            let root = root_of(None, &cwd)?;
            let h = cpt::dispose::holdings(&root, id, &cpt::clock::today(&root)?)?;
            print_json("cpt.holdings/1", &serde_json::to_value(&h).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        ["agreement", "dispose", id] => {
            let root = root_of(None, &cwd)?;
            let today = cpt::clock::today(&root)?;
            let h = cpt::dispose::holdings(&root, id, &today)?;
            let a = cpt::autonomy::Ask { decision: "dispose", compartment: h.reader.as_str(), subject: id, what: "dispose", ..Default::default() };
            let (by, rule) = person_or_rule("cpt agreement dispose", &a, env_session.as_deref(), &root, None)?;
            cpt::diag::note(
                "agreement.dispose",
                format!(
                    "agreement '{id}' ({} → {}): {} file(s) and {} conversation record(s) to delete",
                    h.owner,
                    h.reader,
                    h.held.len(),
                    h.conversations.iter().map(|c| c.records.len()).sum::<usize>()
                ),
            );
            for x in &h.held {
                cpt::diag::note(
                    "agreement.dispose",
                    format!(
                        "  {} {}{}",
                        x.kind,
                        x.path.display(),
                        if x.also.is_empty() { String::new() } else { format!(" (also carries {} other tag(s))", x.also.len()) }
                    ),
                );
            }
            for c in &h.conversations {
                for r in &c.records {
                    cpt::diag::note("agreement.dispose", format!("  conversation {} ({})", r.display(), c.run));
                }
            }
            if !rule && ask("delete them? type the agreement id to confirm: ")? != *id {
                cpt::diag::note("agreement.dispose", "nothing deleted");
                return Ok(ExitCode::from(1));
            }
            // What the sessions used goes into the log first: some records deleted hold it.
            if let (Some(config), Some(state)) = (config_dir(), state_dir()) {
                if let Err(e) = cpt::usage::settle(&root, &config, &state, None) {
                    return Err(format!("what the sessions used could not be recorded first, so nothing is deleted: {e}").into());
                }
            }
            // What has ended is deleted whatever waits for the person: only the backup workers of
            // files not accepted are not run, and their part is left to the next disposal.
            let files = config_dir().zip(state_dir());
            let checked = match &files {
                Some((config, state)) => match files_accepted(Some(&root), config, state, env_session.as_deref()) {
                    Ok(accepted) => Some((config.as_path(), accepted)),
                    Err(e) => {
                        cpt::diag::warn("agreement.dispose", format!("no backup worker is asked: {e}"));
                        None
                    }
                },
                None => None,
            };
            let d = cpt::dispose::dispose(&root, checked.as_ref().map(|(c, a)| (*c, a)), id, &today, &by)?;
            print_json("cpt.disposed/1", &serde_json::to_value(&d).map_err(|e| e.to_string())?);
            Ok(if d.kept.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        ["agreement", "link", owner, reader, id, until, rest @ ..] => {
            if env_session.is_some() || under_a_session() || cpt::external::has_env() {
                return Err(CptError::refused("agreement link requires an operator process"));
            }
            let root = root_of(None, &cwd)?;
            let shown = match rest {
                [] => None,
                ["--apply", pin] if cpt_client::is_sha256(pin) => Some(*pin),
                _ => return Err(usage_of(&a)),
            };
            let link = cpt::agreement::Link::new(owner, reader, id, until)?;
            let answer = link.run(&root, shown, |pin| {
                let ask = cpt::autonomy::Ask { decision: "agreement", compartment: owner, subject: id, what: pin, to: Some(reader), ..Default::default() };
                person_or_rule("cpt agreement link", &ask, env_session.as_deref(), &root, None).map(|(by, _)| by)
            })?;
            print_json("cpt.agreement-link/1", &answer);
            Ok(ExitCode::SUCCESS)
        }
        ["agreement", "list"] => {
            let root = root_of(None, &cwd)?;
            let today = cpt::clock::today(&root)?;
            let dirs = cpt::run::compartments(&root)?;
            let items: Vec<serde_json::Value> = cpt::agreement::load(&root)?
                .iter()
                .map(|x| {
                    let folder = dirs.iter().find(|(c, _)| c == &x.owner).map(|(_, d)| d.join(&x.path));
                    json!({ "id": x.id, "owner": x.owner, "reader": x.reader, "path": x.path, "until": x.until, "backup":x.backup,
                            "in_force": x.in_force(&today), "folder": folder, "folder_exists": folder.as_ref().is_some_and(|f| f.is_dir()) })
                })
                .collect();
            print_json("cpt.agreements/1", &json!(items));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt hold ...`.
pub(crate) fn hold_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["hold"] | ["hold", "list"] => {
            let state = state_folder()?;
            print_json("cpt.holds/1", &json!(cpt::autonomy::holds(&state)?));
            Ok(ExitCode::SUCCESS)
        }
        ["hold", scope, rest @ ..] => {
            if env_session.is_some() || under_a_session() {
                return Err(CptError::people_only("cpt hold is the operator's: a session tells the person what should stop"));
            }
            let (stop, rest) = match rest {
                ["--stop", r @ ..] => (true, r),
                r => (false, r),
            };
            let reason = match rest {
                ["--reason", r @ ..] if !r.is_empty() => r.join(" "),
                _ => return Err(usage_of(&["hold"])),
            };
            let root = root_of(None, &cwd)?;
            let state = state_folder()?;
            let set = cpt::autonomy::hold(&root, &state, scope, &reason, &caller())?;
            // --stop: the sessions running in its scope stop too.
            let mut stopped = Vec::new();
            if stop {
                let compartment = scope.strip_prefix("compartment:");
                if *scope != "all" && compartment.is_none() {
                    return Err("--stop is for all or compartment:<c>: other scopes name no sessions".into());
                }
                for r in cpt::life::unfinished_runs(&root)?.into_iter().filter(|r| r.status == cpt::life::RunStatus::Running) {
                    if compartment.is_none_or(|c| r.compartment.as_str() == c) {
                        cpt::life::stop(&root, &r.run, &format!("hold {scope}: {reason}"), &caller())?;
                        stopped.push(r.run);
                    }
                }
            }
            print_json("cpt.hold/1", &json!({ "scope": scope, "held": true, "new": set, "stopped": stopped }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}
