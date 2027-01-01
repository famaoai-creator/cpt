//! `cpt ext`, `cpt engines`, `cpt connections`, `cpt label`, `cpt console`, `cpt cost` and `cpt close`: what the operator sets up and looks at.

use crate::*;

/// `cpt ext ...`.
pub(crate) fn ext_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["ext", "generation", rest @ ..] => {
            operator_program("cpt ext generation", env_session.as_deref())?;
            let config = config_folder()?;
            let result = match rest {
                ["list"] => {
                    let state = state_folder()?;
                    let items: Vec<_> = cpt::generation_registry::load(&config)?
                        .into_iter()
                        .map(|entry| {
                            let mut value = entry.describe();
                            let relative = format!("{}/{}.json", cpt::generation_registry::DIR, entry.engine.name);
                            let digest = value["sha256"].as_str().unwrap_or_default();
                            value["accepted"] = json!(cpt::ext::require_accepted_file(&state, &relative, digest).is_ok());
                            value
                        })
                        .collect();
                    json!({"items":items})
                }
                ["check", path] => cpt::generation_registry::check(&config, Path::new(path))?,
                ["register", path, expected] => {
                    people_only("cpt ext generation register", env_session.as_deref())?;
                    let state = state_folder()?;
                    cpt::generation_registry::register(find_root(&cwd).as_deref(), &config, &state, Path::new(path), expected)?
                }
                _ => return Err(CptError::usage("usage: cpt ext generation list | check <manifest.json> | register <manifest.json> <sha256>")),
            };
            print_json("cpt.generation-registry/1", &result);
            Ok(ExitCode::SUCCESS)
        }
        ["ext", rest @ ..] => {
            let config = config_folder()?;
            match rest {
                ["points"] => print_json(
                    "cpt.ext-points/1",
                    &json!({
                    "rule": "an extension may narrow, observe, carry, compute or translate; it never grants (grants are the person's files)",
                    "points": cpt::ext::points() }),
                ),
                [] | ["list"] => print_json("cpt.ext/1", &json!({ "items": cpt::ext::installed(&config)? })),
                ["status"] => {
                    let state = state_folder()?;
                    print_json("cpt.ext-status/1", &json!(cpt::ext::standing(find_root(&cwd).as_deref(), &config, &state)?));
                }
                ["accept", file, "--sha256", sha] => {
                    // One file as it is now (its sha256: what the caller wrote or saw), by the
                    // person, or for a program by a live `config` rule that names the file.
                    // The files that declare limits or grants stay the person's.
                    let Some(sha) = cpt_client::sha256_pin(sha) else {
                        return Err(CptError::usage("--sha256 takes the file's sha256 (64 hex digits)"));
                    };
                    let sha = sha.as_str();
                    cpt::ext::governed_path(&config, file)?;
                    let state = state_folder()?;
                    let root = find_root(&cwd);
                    if !person(env_session.as_deref()) {
                        cpt::ext::rule_may_accept(file).map_err(CptError::people_only)?;
                    }
                    let a = cpt::autonomy::Ask { decision: "config", compartment: "*", subject: file, what: "accept", ..Default::default() };
                    let (by, _) = person_or_rule("cpt ext accept", &a, env_session.as_deref(), root.as_deref().unwrap_or(Path::new("")), None)?;
                    let h = cpt::ext::accept_file(root.as_deref(), &config, &state, file, sha, &by, "")?;
                    print_json("cpt.ext-accept/1", &json!({ "accepted": true, "file": file, "sha256": h, "by": by }));
                }
                ["changes"] => {
                    operator_program("cpt ext changes", env_session.as_deref())?;
                    print_json("cpt.ext-changes/1", &cpt::ext::changes::changes(find_root(&cwd).as_deref(), &config, &state_folder()?)?);
                }
                ["accept"] | ["accept", "--shown", _] => {
                    people_only("cpt ext accept", env_session.as_deref())?;
                    let shown = match rest.get(2) {
                        Some(s) => Some(cpt_client::sha256_pin(s).ok_or_else(|| CptError::usage("--shown takes the fingerprint cpt ext changes gave"))?),
                        None => None,
                    };
                    let state = state_folder()?;
                    let before = cpt::ext::accept_shown(find_root(&cwd).as_deref(), &config, &state, shown.as_deref(), &caller())?;
                    let (wrong, unpinned) = cpt::ext::check(&config)?;
                    print_json("cpt.ext-accept/1", &json!({ "accepted": true, "was": before, "wrong": wrong, "unpinned": unpinned }));
                }
                ["propose", args @ ..] => {
                    // A grant (<config>/ext/<name>.toml) for the proposer's own compartment,
                    // waiting in the person's queue: nothing is active until they apply it.
                    let (mut file, mut why, mut name, mut asked) = (None, None, None, None);
                    let mut it = args.iter();
                    while let Some(a) = it.next() {
                        match *a {
                            "--why" => why = Some(*it.next().ok_or("--why needs a value")?),
                            "--name" => name = Some(*it.next().ok_or("--name needs a value")?),
                            "--compartment" => asked = Some(*it.next().ok_or("--compartment needs a value")?),
                            f if !f.starts_with("--") && file.is_none() => file = Some(f),
                            _ => return Err(usage_of(&["ext", "propose"])),
                        }
                    }
                    let file = file.ok_or_else(|| usage_of(&["ext", "propose"]))?;
                    let root = root_of(None, &cwd)?;
                    let in_session = env_session.as_deref().is_some_and(|s| !s.is_empty()) || under_a_session();
                    let own = hook::session_for(env_session.as_deref(), &cwd)?;
                    let c = match (asked.map(cpt::CompartmentId::new).transpose()?, own) {
                        (Some(a), Some(o)) if a != o && in_session => return Err(format!("a session of {o} proposes grants for {o} only, not {a}").into()),
                        (Some(a), None) if in_session => {
                            return Err(format!("cpt ext propose: this session's compartment is not known, so it proposes no grant (not for {a}); run it in the compartment's folder").into())
                        }
                        (Some(a), _) => a,
                        (None, Some(o)) => o,
                        (None, None) => return Err("cpt ext propose: name the compartment it grants for (--compartment <c>), or run it inside one".into()),
                    };
                    let name = match name {
                        Some(n) => n.to_owned(),
                        None => Path::new(file).file_stem().and_then(|s| s.to_str()).ok_or("--name <extension> is needed")?.to_owned(),
                    };
                    let text = cpt::defs::read_source(&root, &c, Path::new(file), &cwd)?;
                    let state = state_folder()?;
                    let p = cpt::proposal::propose_ext(
                        &root,
                        &config,
                        &state,
                        &c,
                        &name,
                        &text,
                        why.unwrap_or_default(),
                        &proposer(env_session.as_deref()),
                        cpt::clock::now_unix(),
                    )?;
                    let subject = format!("proposal:{}", p.id);
                    let q =
                        cpt::queue::sync(&root, &state, cpt::clock::now_unix())?.into_iter().find(|q| q.subject == subject).map(|q| q.id).unwrap_or(subject);
                    print_json("cpt.proposal/1", &serde_json::to_value(&p).map_err(|e| e.to_string())?);
                    cpt::diag::note(
                        "proposal",
                        format!("proposed as {}. The person answers at the terminal: cpt queue answer {q} apply | reject; nothing is active until then", p.id),
                    );
                }
                ["resolve", ext, name, "--compartment", c] => {
                    operator_program("cpt ext resolve", env_session.as_deref())?;
                    let (answer, ready) = cpt::ext::uses::resolve(&root_of(None, &cwd)?, &config, &state_folder()?, ext, name, &cpt::CompartmentId::new(c)?)?;
                    print_json("cpt.ext-resolve/1", &answer);
                    return Ok(ExitCode::from(u8::from(!ready)));
                }
                ["resolve", ..] => return Err(usage_of(&["ext", "resolve"])),
                ["call", ext, name, "--compartment", c, "--contract", contract, "--within", secs, more @ ..] => {
                    operator_program("cpt ext call", env_session.as_deref())?;
                    use cpt::ext::uses::{Asked, MAX_CALL, MAX_WITHIN_SECS};
                    let number = |flag: &str, n: &str, most: u64| match n.parse::<u64>() {
                        Ok(n) if (1..=most).contains(&n) => Ok(n),
                        _ => Err(CptError::usage(format!("{flag} is a whole number from 1 to {most}, not {n:?}"))),
                    };
                    let within = std::time::Duration::from_secs(number("--within", secs, MAX_WITHIN_SECS)?);
                    let answer = match more {
                        [] => 1 << 20,
                        ["--max-answer", n] => number("--max-answer", n, MAX_CALL)?,
                        _ => return Err(usage_of(&["ext", "call"])),
                    };
                    let bytes = cpt_client::files::read_at_most(std::io::stdin().lock(), MAX_CALL)
                        .map_err(|e| CptError::usage(format!("the request on standard input: {e}")))?;
                    let request = serde_json::from_slice(&bytes).map_err(|e| CptError::usage(format!("the request on standard input is not JSON: {e}")))?;
                    let asked = Asked { contract, request, bounds: cpt_client::uses::Bounds { within, answer } };
                    let c = cpt::CompartmentId::new(c)?;
                    let (v, answered) = cpt::ext::uses::call(&root_of(None, &cwd)?, &config, &state_folder()?, ext, name, &c, &asked)?;
                    // On one line: indented, an answer near its limit is over the caller's.
                    println!("{v}");
                    return Ok(ExitCode::from(u8::from(!answered)));
                }
                ["call", ..] => return Err(usage_of(&["ext", "call"])),
                ["files"] => {
                    let state = state_folder()?;
                    print_json("cpt.ext-files/1", &json!({ "config": config, "items": cpt::ext::files(&config, &state) }));
                }
                ["check"] => {
                    let (mut wrong, unpinned) = cpt::ext::check(&config)?;
                    // Worth knowing, not wrong: accepted grants that name a program by bare name.
                    let mut warnings = cpt::proposal::bare_programs(&config)?;
                    // And what a loaded adapter publishes that only built-in adapters are asked for.
                    warnings.extend(cpt::ext::adapter_notes(&config)?);
                    let uses = cpt::ext::uses::check(find_root(&cwd).as_deref(), &config, &state_folder()?)?;
                    wrong.extend(uses.wrong);
                    warnings.extend(uses.warnings);
                    let ok = wrong.is_empty();
                    print_json("cpt.ext-check/1", &json!({ "ok": ok, "wrong": wrong, "unpinned": unpinned, "warnings": warnings, "uses": uses.items }));
                    if !ok {
                        return Ok(ExitCode::from(1));
                    }
                }
                _ => return Err(usage_of(&["ext"])),
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt engines ...`.
pub(crate) fn engines_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["engines", rest @ ..] => {
            let all = cpt::perceive::engines(config_dir().as_deref())?;
            let state = state_folder()?;
            let reg = cpt::runtime::Registry::load(config_dir().as_deref(), &state)?;
            let mut rows = Vec::new();
            let target = rest.first().map(|dir| locate(Path::new(dir), &cwd)).transpose()?;
            let rule = target.as_ref().map(|t| merge_traced(std::slice::from_ref(t))).transpose()?;
            let session = env_session.as_deref().map(cpt::CompartmentId::new).transpose()?;
            for e in &all {
                let usable = match (&rule, e.exts.first()) {
                    (Some(r), Some(x)) => {
                        Some(cpt::perceive::candidates(std::slice::from_ref(e), e.verb, x, r, Some(&reg), std::slice::from_ref(&e.name)).is_ok())
                    }
                    _ => None,
                };
                let pending = e.generation_registration.as_ref().and_then(|registration| {
                    cpt::ext::require_accepted_file(&state, &format!("{}/{}.json", cpt::generation_registry::DIR, e.name), &registration.manifest_sha256)
                        .err()
                        .map(|e| e.message)
                });
                let pending = pending.or_else(|| {
                    target.as_ref().and_then(|t| cpt::perceive::check_media_sign_in(e, &state, session.as_ref().or(t.location.compartment())).err())
                });
                let usable = if pending.is_some() { Some(false) } else { usable };
                let why_not = pending.or_else(|| cpt::perceive::usable(e, Some(&reg)).err());
                let runs = if e.builtin { "this machine" } else { "a connection" };
                rows.push(json!({ "name": e.name, "verb": e.verb, "runs_on": runs,
                                  "source_video":cpt::perceive::accepts_video(e),"reference_image": cpt::perceive::accepts_reference(e),"quality_rank":e.quality_rank,"estimate_microusd":e.estimate_microusd,
                                  "model_ref": e.model_ref, "model": e.generation_model.as_ref().map(|m| &m.model), "exts": e.exts, "tools": e.tools,
                                  "roles":e.roles,"optional_tools": e.optional_tools, "platforms": e.platforms, "usable": usable, "unusable_here": why_not }));
            }
            print_json("cpt.engines/1", &json!(rows));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt connections ...`.
pub(crate) fn connections_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["connections"] | ["connections", "list"] => {
            let config = config_folder()?;
            let c = cpt::connect::Connections::load(&config)?;
            let mut items = Vec::new();
            let mut builtin: Vec<String> = cpt::connect::built_in_names().into_iter().filter(|n| *n != "cpt").map(str::to_owned).collect();
            builtin.extend(cpt::hosted::kinds());
            for (name, is_builtin) in builtin.into_iter().map(|n| (n, true)).chain(c.names().into_iter().map(|n| (n, false))) {
                let Some(k) = c.kind(&name) else { continue };
                let v = match k {
                    cpt::connect::Kind::Llm { agent, choice, contract, .. } => {
                        json!({ "kind": "llm", "agent": format!("{agent:?}").to_lowercase(), "model": choice.model, "models": choice.models, "tiers":choice.tiers, "effort": choice.effort, "retention": contract.retention.map(|r| r.to_string()), "routing": contract.routing })
                    }
                    cpt::connect::Kind::Connector(_) => json!({ "kind": "connector" }),
                    cpt::connect::Kind::Engine(_) => json!({ "kind": "engine" }),
                    cpt::connect::Kind::Web => json!({ "kind": "web" }),
                    cpt::connect::Kind::Hosted(k) => json!({ "kind": k }),
                    cpt::connect::Kind::Host => json!({ "kind": "host" }),
                    cpt::connect::Kind::External => json!({ "kind": "external" }),
                };
                let mut v = v;
                v["name"] = json!(name);
                v["builtin"] = json!(is_builtin);
                items.push(v);
            }
            print_json("cpt.connections/1", &json!({ "file": config.join(cpt::connect::CONNECTIONS_FILE), "items": items }));
            Ok(ExitCode::SUCCESS)
        }
        ["connections", "check"] => {
            // A candidate connections.toml ({"text": ...} on stdin): whether cpt would take it.
            let input = stdin_request("cpt connections check")?;
            let v: serde_json::Value = serde_json::from_str(&input).map_err(|e| format!("cpt connections check reads {{\"text\": ...}}: {e}"))?;
            let r = cpt::connect::Connections::parse(v["text"].as_str().unwrap_or_default());
            print_json("cpt.connections-check/1", &json!({ "ok": r.is_ok(), "error": r.err() }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// The whole label text a proposal of compartment `id` is for: as given, or the edit form, which
/// cpt merges into the label as it is (the proposer need not write it whole). A conflict is
/// refused, not proposed: the person reading the change could not tell what was never merged.
fn text_to_propose(root: &Path, id: &str, v: &serde_json::Value) -> Result<String, CptError> {
    let (fragment, removals) = match edit_form(v)? {
        EditForm::Text(text) => return Ok(text),
        EditForm::Parts(fragment, removals) => (fragment, removals),
    };
    let (outcome, _) = cpt::label::edit_preview(root, id, fragment, &removals)?;
    if outcome.conflicts.is_empty() {
        return Ok(outcome.text);
    }
    let at: Vec<String> = outcome.conflicts.iter().map(|c| format!("{} (the label says {}, the fragment asks {})", c.path, c.existing, c.requested)).collect();
    Err(format!("the edit conflicts with the label as it is, so it is not proposed: {}", at.join("; ")).into())
}

/// Say what was proposed, now that it waits in the person's queue.
fn proposed(root: &Path, state: &Path, p: &cpt::proposal::Proposal) -> Result<ExitCode, CptError> {
    cpt::queue::sync(root, state, cpt::clock::now_unix())?;
    print_json("cpt.proposal/1", &serde_json::to_value(p).map_err(|e| e.to_string())?);
    cpt::diag::note("proposal", format!("proposed as {}: it waits in cpt queue for the person's apply or reject", p.id));
    Ok(ExitCode::SUCCESS)
}

/// `cpt label ...`.
pub(crate) fn label_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["label", "show"] => {
            let root = root_of(None, &cwd)?;
            // The labels are shown also while connections.toml cannot be read (other commands
            // say why it cannot).
            let c = config_folder().ok().and_then(|d| cpt::connect::Connections::load(&d).ok());
            print_json("cpt.labels/1", &json!({ "items": cpt::label::show(&root, &|l| c.as_ref().and_then(|c| c.blocked(l)))? }));
            Ok(ExitCode::SUCCESS)
        }
        // Read only: would this text hold as the compartment's label, and what would it
        // widen? (`cpt label set` decides the same way: a face shows it before asking.)
        ["label", "check", id] => {
            let root = root_of(None, &cwd)?;
            let input = stdin_request("cpt label check")?;
            let v: serde_json::Value = serde_json::from_str(&input)
                .map_err(|e| format!("cpt label check reads {{\"text\": ...}} or the edit form ({{\"merge\": ..., \"remove\": [...]}}): {e}"))?;
            let config = config_folder()?;
            let c = cpt::connect::Connections::load(&config)?;
            // Either the whole text as given, or the edit form computed against the label as
            // it is (what `cpt label edit` would write, read only): the answer adds the text
            // and what of the fragment it still would not say.
            let (text, mut out) = match edit_form(&v)? {
                EditForm::Text(text) => (text, json!({})),
                EditForm::Parts(fragment, removals) => {
                    let (outcome, before) = cpt::label::edit_preview(&root, id, fragment, &removals)?;
                    let more = json!({ "text": outcome.text, "conflicts": outcome.conflicts, "before_sha256": before });
                    (outcome.text, more)
                }
            };
            out["compartment"] = json!(id);
            match cpt::label::check(&root, id, &text, &|n| c.kind(n).is_some()) {
                Ok(w) => {
                    out["ok"] = json!(true);
                    out["widens"] = json!(w);
                    let before = cpt::label::text_of(&root, id)?;
                    out["frame"] = json!(cpt::frame::judge(&cpt::frame::of(&root, &config, &state_folder()?, id), &before, &text));
                }
                Err(e) => {
                    out["ok"] = json!(false);
                    out["error"] = json!(e.to_string());
                }
            }
            print_json("cpt.label-check/1", &out);
            Ok(ExitCode::SUCCESS)
        }
        // The frame of a compartment (see cpt::frame): what it says, and a proposal of one.
        ["label", "frame", "show", id] => {
            let root = root_of(None, &cwd)?;
            operator_program("cpt label frame", env_session.as_deref())?;
            print_json("cpt.label-frame/1", &cpt::frame::show(&root, &config_folder()?, &state_folder()?, id)?);
            Ok(ExitCode::SUCCESS)
        }
        ["label", "frame", "propose", id] => {
            let root = root_of(None, &cwd)?;
            operator_program("cpt label frame", env_session.as_deref())?;
            let input = stdin_request("cpt label frame propose")?;
            let v: serde_json::Value = serde_json::from_str(&input).map_err(|e| {
                format!("cpt label frame propose reads {{\"text\": ..., \"why\": ...}} or the edit form of the label ({{\"merge\": ..., \"remove\": [...], \"why\": ...}}): {e}")
            })?;
            let text = text_to_propose(&root, id, &v)?;
            let (config, state) = (config_folder()?, state_folder()?);
            let c = cpt::connect::Connections::load(&config)?;
            let why = v["why"].as_str().unwrap_or_default();
            let known = |n: &str| c.kind(n).is_some();
            let p = cpt::proposal::propose_frame(&root, &config, &state, id, &text, why, &known, &proposer(None), cpt::clock::now_unix())?;
            proposed(&root, &state, &p)
        }
        ["label", "propose", id] => {
            // A change of a label, for the person to apply with one word in the queue. A
            // session proposes for its own compartment only.
            let root = root_of(None, &cwd)?;
            if let Some(own) = env_session.as_deref().filter(|s| !s.is_empty()) {
                if own != *id {
                    return Err(format!("a session of {own} proposes changes to {own}'s label only").into());
                }
            }
            let input = stdin_request("cpt label propose")?;
            let v: serde_json::Value = serde_json::from_str(&input).map_err(|e| {
                format!("cpt label propose reads {{\"text\": ..., \"why\": ...}} or the edit form ({{\"merge\": ..., \"remove\": [...], \"why\": ...}}): {e}")
            })?;
            let state = state_folder()?;
            let text = text_to_propose(&root, id, &v)?;
            let p = cpt::proposal::propose_label(
                &root,
                &state,
                id,
                &text,
                v["why"].as_str().unwrap_or_default(),
                &proposer(env_session.as_deref()),
                cpt::clock::now_unix(),
            )?;
            proposed(&root, &state, &p)
        }
        ["label", "set", id] => {
            let root = root_of(None, &cwd)?;
            let input = stdin_request("cpt label set")?;
            let v: serde_json::Value = serde_json::from_str(&input).map_err(|e| format!("cpt label set reads {{\"text\": ..., \"was\": sha256}}: {e}"))?;
            let text = v["text"].as_str().ok_or("text")?;
            // Narrowing a label may be a label rule's; widening it only a label rule's that
            // names it (what = ["widen"]). Otherwise an agent or a program proposes it.
            let (by, may_widen) = match cpt::label::narrows(&root, id, text)? {
                None => {
                    let a = cpt::autonomy::Ask { decision: "label", compartment: id, subject: id, what: "narrow", ..Default::default() };
                    let (by, rule) = person_or_rule("cpt label set", &a, env_session.as_deref(), &root, None)?;
                    (by, !rule)
                }
                Some(wider) => {
                    let a = cpt::autonomy::Ask { decision: "label", compartment: id, subject: id, what: "widen", ..Default::default() };
                    let what =
                        format!("cpt label set that widens the label ({wider}; or cpt label propose {id}, for the person's one-word apply in cpt queue)");
                    (person_or_rule(&what, &a, env_session.as_deref(), &root, None)?.0, true)
                }
            };
            let config = config_folder()?;
            let c = cpt::connect::Connections::load(&config)?;
            let r = cpt::label::set(&root, id, text, v["was"].as_str(), &|n| c.kind(n).is_some(), &by, may_widen)?;
            print_json("cpt.label-set/1", &r);
            Ok(ExitCode::SUCCESS)
        }
        ["label", "edit", id, rest @ ..] => {
            // The same change of a label as `label set`, but by parts: a TOML fragment to
            // merge in (add-only, idempotent, what the label already says differently is
            // reported as conflicts, never overwritten) and keys or array entries to take
            // away. The merge is computed under the label's lock, so a change made since
            // the caller read it is merged with, not lost.
            let root = root_of(None, &cwd)?;
            let input = match rest {
                [] => stdin_request("cpt label edit")?,
                ["--in", file] => cpt_client::files::read_text_at_most(Path::new(file), STDIN_REQUEST_BYTES)
                    .map_err(|e| format!("cpt label edit: cannot read request (maximum 1 MiB): {e}"))?,
                _ => return Err(usage_of(&a)),
            };
            let v: serde_json::Value = serde_json::from_str(&input)
                .map_err(|e| format!("cpt label edit reads {{\"merge\": toml, \"remove\": [{{\"path\": [...], \"entry\": ...}}], \"was\": sha256}}: {e}"))?;
            let (fragment, removals) = match edit_form(&v)? {
                EditForm::Parts(fragment, removals) => (fragment, removals),
                EditForm::Text(_) => {
                    return Err("cpt label edit reads the edit form ({\"merge\": ..., \"remove\": [...]}): the whole text is cpt label set's".into())
                }
            };
            // Narrowing or widening is decided as for `label set`, here on the merge as it
            // would come out against the label read now; the write decides again, under the
            // lock, against the label as it is then.
            let preview = cpt::label::edit_preview(&root, id, fragment, &removals)?.0.text;
            let (by, may_widen) = label_authority(&root, id, &preview, env_session.as_deref())?;
            let config = config_folder()?;
            let c = cpt::connect::Connections::load(&config)?;
            let r = cpt::label::edit(&root, id, fragment, &removals, v["was"].as_str(), &|n| c.kind(n).is_some(), &by, may_widen)?;
            print_json("cpt.label-edit/1", &r);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// What a change of a text cpt manages is given as: the whole text (`{"text"}`), or the edit
/// form's merge fragment and removals (`{"merge"?, "remove"?}`, at least one of them).
enum EditForm<'a> {
    Text(String),
    Parts(Option<&'a str>, Vec<cpt::merge::Removal>),
}

/// Read which form of the change `v` gives, as `cpt label edit`, `cpt label check` and
/// `cpt config put` read it. A part that is there but is not what it should be is refused,
/// never read as absent: the rest (a removal) would otherwise be done without it.
fn edit_form(v: &serde_json::Value) -> Result<EditForm<'_>, CptError> {
    let string = |key: &str| match &v[key] {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Ok(Some(s.as_str())),
        _ => Err(CptError::usage(format!("{key}: a string (TOML text)"))),
    };
    let merge = string("merge")?;
    if let Some(t) = string("text")? {
        if v.get("merge").is_some() || v.get("remove").is_some() {
            return Err("text or the edit form (merge, remove): not both".into());
        }
        return Ok(EditForm::Text(t.to_owned()));
    }
    let fragment = merge.filter(|f| !f.trim().is_empty());
    let removals: Vec<cpt::merge::Removal> = match v.get("remove") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(r) => serde_json::from_value(r.clone()).map_err(|e| format!("remove: [{{\"path\": [key, ...], \"entry\": ...}}]: {e}"))?,
    };
    if fragment.is_none() && removals.is_empty() {
        return Err("a merge or removals, or there is nothing to do".into());
    }
    Ok(EditForm::Parts(fragment, removals))
}

/// `cpt console ...`.
pub(crate) fn console_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["console", rest @ ..] => {
            let state = state_folder()?;
            let root = find_root(&cwd);
            match rest {
                ["grant", "--pid", pid, more @ ..] => {
                    // Only a person at a terminal gives a console the right to act for them.
                    use std::io::IsTerminal;
                    if env_session.is_some() || under_a_session() || !std::io::stdin().is_terminal() {
                        return Err(CptError::people_only("cpt console grant is for a person at a terminal, outside cpt run"));
                    }
                    let pid: u32 = pid.parse().map_err(|_| "--pid: a process id")?;
                    let hours = match more {
                        [] => 12,
                        ["--hours", h] => h.parse().map_err(|_| "--hours: a number")?,
                        _ => return Err(usage_of(&["console"])),
                    };
                    let root = root.ok_or("cpt console grant runs in a managed tree")?;
                    let by = cpt::work::actor(true, None);
                    let (g, token) = cpt::console::grant(&root, &state, pid, hours, &by)?;
                    print_json("cpt.console-grant/1", &json!({ "grant": g.id, "token": token, "pid": g.pid, "expires": g.expires, "root": g.root }));
                }
                ["revoke", id] => {
                    // The console ends its own grant; the person, or a program by a console
                    // rule (what = ["revoke"]), may end any: it only narrows.
                    let own = env_session.is_none() && !under_a_session() && cpt::console::held(&state, root.as_deref()).is_some_and(|g| g.id == *id);
                    let by = if own {
                        "console".to_owned()
                    } else {
                        let subject = format!("console:{id}");
                        let a = cpt::autonomy::Ask { decision: "console", compartment: "*", subject: &subject, what: "revoke", ..Default::default() };
                        let here = root.clone().unwrap_or_else(|| cwd.clone());
                        person_or_rule("cpt console revoke", &a, env_session.as_deref(), &here, None)?.0
                    };
                    let gone = cpt::console::revoke(root.as_deref(), &state, id, &by)?;
                    print_json("cpt.console-revoke/1", &json!({ "grant": id, "revoked": gone }));
                }
                [] | ["list"] => {
                    if env_session.is_some() || under_a_session() {
                        return Err(CptError::people_only("cpt console list is for the person, not an agent session"));
                    }
                    let items: Vec<serde_json::Value> = cpt::console::list(&state)
                        .into_iter()
                        .map(|g| json!({ "grant": g.id, "pid": g.pid, "root": g.root, "by": g.by, "created": g.created, "expires": g.expires }))
                        .collect();
                    print_json("cpt.console-grants/1", &json!({ "items": items, "this": by_console() }));
                }
                _ => return Err(usage_of(&["console"])),
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt cost ...`.
pub(crate) fn cost_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["cost", rest @ ..] => {
            if env_session.is_some() {
                return Err("cpt cost reads every compartment's record; run it outside cpt run".into());
            }
            let (mut since, mut until, mut by, mut dir, mut rest) = (None, None, "compartment,llm,model".to_owned(), None, rest);
            loop {
                match rest {
                    ["--since", d, tail @ ..] => (since, rest) = (Some(*d), tail),
                    ["--until", d, tail @ ..] => (until, rest) = (Some(*d), tail),
                    ["--by", b, tail @ ..] => (by, rest) = (b.to_string(), tail),
                    [d, tail @ ..] if dir.is_none() && !d.starts_with('-') => (dir, rest) = (Some(*d), tail),
                    [] => break,
                    _ => return Err(CptError::usage("usage: cpt cost [--since <date>] [--until <date>] [--by <keys>] [<dir>]")),
                }
            }
            for d in since.iter().chain(until.iter()) {
                if !cpt::clock::is_date(d) || cpt::clock::parse(d).is_none() {
                    return Err(CptError::usage(format!("'{d}' is not a date (YYYY-MM-DD)")));
                }
            }
            if since.zip(until).is_some_and(|(start, end)| start > end) {
                return Err(CptError::usage("use a --since date on or before --until"));
            }
            let keys: Vec<&str> = by.split(',').map(str::trim).filter(|k| !k.is_empty()).collect();
            if let Some(k) = keys.iter().find(|k| !["compartment", "llm", "model", "effort", "role", "work", "run", "day", "month"].contains(k)) {
                return Err(format!("cannot sum by '{k}': use compartment, llm, model, effort, role, work, run, day or month").into());
            }
            let start = dir.map_or_else(|| cwd.clone(), |d| cwd.join(d));
            let root = cpt::find_root(&start).ok_or_else(|| not_managed(&start))?;
            let config = config_folder()?;
            let state = state_folder()?;
            let settled = cpt::usage::settle(&root, &config, &state, None)?;
            let configured = cpt::prices::load(&config)?;
            let price_file = configured.as_ref().map(|_| config.join(cpt::prices::PRICES_FILE));
            let prices = cpt::prices::effective(configured);
            let rows = cpt::usage::report(&root, Some(&prices), &keys, since, until)?;
            let generation = cpt::usage::generation_report(&root, Some(&prices), &keys, since, until)?;
            let today = cpt::clock::date(cpt::clock::now_unix());
            let mut budgets = Vec::new();
            for c in cpt::budget::load(&config)?.keys() {
                match cpt::budget::standing(&root, &config, c, &today) {
                    Ok(Some(s)) => budgets.push(json!(s)),
                    Ok(None) => {}
                    Err(e) => budgets.push(json!({ "compartment": c, "error": e.message })),
                }
            }
            // The total of what has a price; what has none is named beside it.
            let mut total = cpt::prices::Tokens::default();
            let mut cost = 0.0;
            let mut unpriced = std::collections::BTreeSet::new();
            for r in &rows {
                total.add(&r.tokens);
                cost += r.priced_subtotal;
                if !cost.is_finite() {
                    return Err("usage cost overflow: narrow the report date range".into());
                }
                unpriced.extend(r.unpriced.iter().cloned());
            }
            print_json(
                "cpt.cost/1",
                &json!({
                    "schema": "cpt.cost/1",
                    "generation":generation,
                    "budgets": budgets,
                    "rows": rows,
                    "total": { "tokens": total, "cost": cost,
                               "unpriced": unpriced, "complete": unpriced.is_empty() },
                    "currency": prices.currency,
                    "prices": price_file,
                    "basis": "list price of the tokens the agents recorded; not what a subscription or a contract bills",
                    "settled_now": settled.len(),
                }),
            );
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt close ...`.
pub(crate) fn close_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["close", name, rest @ ..] => {
            let delete_data = match rest {
                [] => false,
                ["--delete-data"] => true,
                _ => return Err(CptError::usage("usage: cpt close <compartment> [--delete-data]")),
            };
            let id = cpt::CompartmentId::new(name)?;
            let root = root_of(None, &cwd)?;
            // Deleting the data: under the label's lock, so nothing lands in out/ (an accept)
            // between the look at the handover and the backup and the close.
            let _lock = if delete_data { Some(cpt::label::lock(&root, id.as_str())?) } else { None };
            let handed_over = delete_data && cpt::handover::handed_over(&root, &id)?;
            let backed_up = delete_data && cpt::backup::backed_up(&root, &id)?;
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
            let (by, rule) = person_or_rule("cpt close", &a, env_session.as_deref(), &root, None)?;
            // The person may delete what was never handed over: told so before confirming.
            if !rule && delete_data && !handed_over {
                cpt::diag::CPT
                    .compartment(id.as_str())
                    .warn("close.unsaved", format!("no bundle holds '{id}''s out/ as it is now (cpt handover plan/pack): its data goes without a handover"));
            }
            if !rule && delete_data && !backed_up {
                cpt::diag::CPT
                    .compartment(id.as_str())
                    .warn("close.unsaved", format!("no backup holds '{id}' as it is now (cpt backup plan/pack): its data goes without a backup"));
            }
            if !rule && ask(&format!("close '{id}'{}? type the name to confirm: ", if delete_data { " and delete its data" } else { "" }))? != id.as_str() {
                cpt::diag::CPT.compartment(id.as_str()).note("close", "not closed");
                return Ok(ExitCode::from(1));
            }
            let state = state_folder()?;
            let config = config_folder()?;
            let r = cpt::life::close(&root, &id, &state.join("agents"), &config, delete_data, &by)?;
            print_json("cpt.close/1", &serde_json::to_value(&r).map_err(|e| e.to_string())?);
            if !r.tagged_elsewhere.is_empty() {
                cpt::diag::CPT.compartment(id.as_str()).warn(
                    "close.tagged",
                    format!("{} file(s) elsewhere still carry '{id}' information; delete them or keep them as your agreements allow", r.tagged_elsewhere.len()),
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt memory`: what a compartment's agents remember, made visible; and `cpt memory
/// forget`: forgetting memory units (see cpt::memory).
pub(crate) fn memory_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt memory", env_session)?;
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    let config = config_folder()?;
    match a {
        ["memory", "forget", name, rest @ ..] => {
            let id = cpt::CompartmentId::new(name)?;
            let mut files: Vec<String> = Vec::new();
            let mut about: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i] {
                    "--file" => {
                        files.push(rest.get(i + 1).ok_or_else(|| usage_of(&["memory", "forget"]))?.to_string());
                        i += 1;
                    }
                    "--about" => {
                        if about.is_some() {
                            return Err(CptError::usage("--about is given once"));
                        }
                        about = Some(rest.get(i + 1).ok_or_else(|| usage_of(&["memory", "forget"]))?.to_string());
                        i += 1;
                    }
                    _ => return Err(usage_of(&["memory", "forget"])),
                }
                i += 1;
            }
            if files.is_empty() && about.is_none() {
                return Err(CptError::usage("cpt memory forget <compartment> --file <unit>... or --about <text> (cpt memory lists the units)"));
            }
            if let Some(a) = &about {
                if a.trim().is_empty() || a.chars().any(cpt::name::control) {
                    return Err(CptError::usage("--about is the text remembered, without control characters"));
                }
            }
            let a = cpt::autonomy::Ask { decision: "memory", compartment: id.as_str(), subject: id.as_str(), what: "forget", ..Default::default() };
            let (by, rule) = person_or_rule("cpt memory forget", &a, env_session, &root, None)?;
            let v = cpt::memory::forget(&root, &state, Some(&config), &id, &files, about.as_deref(), &by)?;
            let n = v["forgotten"].as_array().map(|f| f.len()).unwrap_or_default();
            print_json("cpt.memory-forget/1", &v);
            let count = |field: &str| v[field].as_array().map_or(0, Vec::len);
            let failed = count("kept");
            if !rule || failed > 0 {
                cpt::diag::CPT.compartment(id.as_str()).note(
                    "memory.forget",
                    format!("'{id}': {n} forgotten, {failed} failed, {} protected matches, {} unscanned", count("remaining"), count("unscanned")),
                );
            }
            Ok(if failed > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
        ["memory", rest @ ..] => {
            let mut compartment: Option<cpt::CompartmentId> = None;
            let mut about: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i] {
                    "--about" => {
                        if about.is_some() {
                            return Err(CptError::usage("--about is given once"));
                        }
                        about = Some(rest.get(i + 1).ok_or_else(|| usage_of(&["memory"]))?.to_string());
                        i += 1;
                    }
                    w if !w.starts_with("--") && compartment.is_none() => compartment = Some(cpt::CompartmentId::new(w)?),
                    _ => return Err(usage_of(&["memory"])),
                }
                i += 1;
            }
            if let Some(a) = &about {
                if a.trim().is_empty() || a.chars().any(cpt::name::control) {
                    return Err(CptError::usage("--about is the text looked for, without control characters"));
                }
            }
            print_json("cpt.memory/1", &cpt::memory::inventory(&root, &state, Some(&config), compartment.as_ref(), about.as_deref())?);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(a)),
    }
}

/// `cpt config get <file>` and `cpt config put [--in <file>]` (a `cpt.config-put/1` request):
/// the operator's files, read and written through cpt by an operator's program.
pub(crate) fn config_cmd(rest: &[&str], env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt config", env_session)?;
    let config = config_folder()?;
    match rest {
        ["get", file] => {
            print_json("cpt.config-get/1", &cpt::ext::config_get(&config, file)?);
            Ok(ExitCode::SUCCESS)
        }
        ["put", args @ ..] => {
            let (v, _) = request_of(args)?;
            if v["schema"] != "cpt.config-put/1" {
                return Err(CptError::usage(format!("not a cpt.config-put/1 request (schema {})", v["schema"])));
            }
            let if_sha256 = match &v["if_sha256"] {
                serde_json::Value::Null => None,
                serde_json::Value::String(s) => Some(s.as_str()),
                _ => return Err(CptError::usage("not a cpt.config-put/1 request: if_sha256 is a string")),
            };
            let if_no_conflict = match &v["if_no_conflict"] {
                serde_json::Value::Null => false,
                serde_json::Value::Bool(b) => *b,
                other => return Err(CptError::usage(format!("if_no_conflict: true or false, not {other}"))),
            };
            let state = state_folder()?;
            let root = std::env::current_dir().ok().and_then(|d| find_root(&d));
            // The whole text as given, or the edit form: a fragment merged into the file as
            // it is under its lock, keys or array entries taken away — never overwritten,
            // conflicts answered.
            let file = v["file"]
                .as_str()
                .ok_or_else(|| CptError::usage("not a cpt.config-put/1 request: it gives file, and text or the edit form (merge, remove)"))?;
            let mut answer = match edit_form(&v)? {
                EditForm::Text(text) => cpt::ext::config_put(root.as_deref(), &config, &state, file, &text, if_sha256, &caller())?,
                EditForm::Parts(fragment, removals) => {
                    cpt::ext::config_merge(root.as_deref(), &config, &state, file, fragment, &removals, if_sha256, if_no_conflict, &caller())?
                }
            };
            answer["next"] = json!(if cpt::ext::rule_may_accept(file).is_ok() {
                "the person runs cpt ext accept, or a program asks a config rule: cpt ext accept <file> --sha256 <sha256>"
            } else {
                "the person looks at it and runs cpt ext accept (a change to the gate, controls or ext is the person's to accept)"
            });
            print_json("cpt.config-put/1", &answer);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["config"])),
    }
}

/// Local observations only. Never sign in, run a probe, write a baseline or interpret
/// a configured agent as proof of a working account.
pub(crate) fn guide_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    operator_program("cpt guide", env_session)?;
    let (words, flags) = flags_of(args, &["compartment", "kit"], "cpt guide")?;
    if !words.is_empty() || args.len() != flags.len() * 2 || flags.get("kit").is_some_and(|name| !cpt::process::name_ok(name)) {
        return Err(usage_of(&["guide"]));
    }
    let first = "cpt do (describe the result you want and review the setup before it starts). Preview only: cpt do --what '<goal>' --json";
    let Some(root) = find_root(cwd) else {
        print_json(
            "cpt.guide/1",
            &json!({"stage":"root", "next":first, "manual":"To set up by hand: choose an empty folder for your tree, create .cpt-root.toml there, then run cpt guide."}),
        );
        return Ok(ExitCode::SUCCESS);
    };
    let (all, inactive_personal) = cpt::intake::active_inventory(&root)?;
    let names: Vec<_> = all.iter().filter(|c| !c.id.is_common()).map(|c| c.id.as_str()).collect();
    let selected = match flags.get("compartment") {
        Some(name) => Some(
            all.iter()
                .find(|c| c.id.as_str() == name && !c.id.is_common())
                .ok_or_else(|| CptError::not_found(format!("'{name}' is not an active work compartment: run cpt guide at the root")))?,
        ),
        None => {
            // Use the same label as work and run. Never fall back to an outer
            // compartment when a nested label is invalid, shared or inactive.
            match locate(cwd, cwd).map_err(|_| CptError::refused("Cannot resolve this folder. Check its labels locally with cpt which ."))?.location {
                Location::Compartment { label_dir, .. } => all.iter().find(|c| !c.id.is_common() && c.dir == label_dir),
                Location::Unlabeled { .. } if names.len() == 1 => all.iter().find(|c| !c.id.is_common()),
                _ => None,
            }
        }
    };
    let mut out = json!({"managed_root":root,"compartments":names,"common":all.iter().any(|c| c.id.is_common()),"input_flow":input_flow(&root,&all,selected,inactive_personal)});
    if let Some(name) = flags.get("kit") {
        out["requested_kit"] = json!(name);
    }
    let Some(c) = selected else {
        let (stage, mut next) = if names.is_empty() {
            out["manual"] = json!("At the root: cpt new company-a");
            ("create", first.to_owned())
        } else {
            ("select", "cpt guide --compartment <name>".to_owned())
        };
        if let Some(name) = flags.get("kit").filter(|_| stage == "select") {
            next.push_str(&format!(" --kit {name}"));
        }
        out["stage"] = json!(stage);
        out["next"] = json!(next);
        print_json("cpt.guide/1", &out);
        return Ok(ExitCode::SUCCESS);
    };
    let config = config_folder()?;
    let state = state_folder()?;
    let accepted = cpt::ext::preview(&config, &state)?.accepted;
    let exe = std::env::current_exe().ok();
    let mut stage = "allow";
    let preview = format!("cpt do --compartment {} --what '<goal>' --json (preview the task and which AI would receive your input before allowing it)", c.id);
    let mut next = preview.as_str();
    let mut ai = Vec::new();
    match cpt::connect::Connections::load(&config).and_then(|defs| defs.resolve(&c.label)) {
        Err(_) => {
            // Parser errors can quote whole config lines. This answer is shared with MCP.
            out["problem"] = json!("Cannot resolve connections. Check connections.toml, generation registrations and this label's allow list locally.");
            stage = "connections";
            next = "cpt connections list";
        }
        Ok(allowed) => {
            for (name, kind) in allowed {
                if let cpt::connect::Kind::Llm { agent, .. } = kind {
                    let installed = cpt::adapter::for_agent(agent).map(|a| cpt::adapter::program_to_run(a, exe.as_deref()).is_ok());
                    if ai.is_empty() {
                        (stage, next) = if installed == Some(false) {
                            ("program", "cpt agents (install the selected agent or change allow)")
                        } else {
                            ("plan", "cpt run --print")
                        };
                    }
                    ai.push(json!({"connection":name,"agent":agent.name(),"program_found":installed}));
                }
            }
        }
    }
    let kit_command;
    if let Some(name) = flags.get("kit") {
        let manifest = config.join(cpt::kit::DIR).join(name).join("kit.toml");
        if matches!(manifest.try_exists(), Ok(false)) {
            stage = "install";
            kit_command = format!("cpt kit check <path-to-{name}> (then review and install it with cpt kit install <path-to-{name}>)");
            next = &kit_command;
        } else {
            let st = cpt::kit::status(&root, &config, Some(&state), name, Some(c))
                .map_err(|_| CptError::refused("Cannot inspect this kit. Check cpt kit status locally."))?;
            out["kit"] = json!({"name":name,"all_adopted":st["all_adopted"],"missing_required":st["missing_required"],"missing_uses":st["missing_uses"]});
            if st["ready"] != true {
                stage = "kit";
                kit_command = if st["all_adopted"] != true {
                    format!("cpt kit adopt {name} --compartment {} (then cpt queue for what is proposed; cpt kit status {name} --compartment {} shows what is missing)", c.id, c.id)
                } else if st["requires_satisfied"] == true {
                    format!("cpt kit status {name} --compartment {} (other extensions' programs it needs cannot be used yet)", c.id)
                } else {
                    format!("cpt kit status {name} --compartment {} (definitions it requires are missing)", c.id)
                };
                next = &kit_command;
            }
        }
    }
    let (mut stage, mut next) = if accepted || matches!(stage, "connections" | "install") {
        (stage, next.to_owned())
    } else {
        ("extensions", "cpt ext status (review changes before cpt ext accept)".to_owned())
    };
    // The secrets the compartment's allowed connections and channels still need: always named
    // in the answer, and what the guide hands out next once everything else is in place.
    let missing_secrets = secrets_missing(&config, &c.id, cwd)?;
    if stage == "plan" && !missing_secrets.is_empty() {
        stage = "secrets";
        next = format!("cpt secret setup {}", c.id);
    }
    out["missing_secrets"] = json!(missing_secrets);
    out["folder"] = json!(c.dir);
    out["compartment"] = json!(c.id);
    out["extensions_accepted"] = json!(accepted);
    if !flags.contains_key("kit") {
        match cpt::kit::overview(&root, &config, &state, c, accepted) {
            Ok(v) => out["kit_overview"] = v,
            Err(_) => out["kit_overview_unavailable"] = json!(true),
        }
    }
    out["allowed_llms"] = json!(ai);
    out["stage"] = json!(stage);
    out["next"] = json!(next);
    out["manual"] = json!("cpt work open --goal 'First summary' --artifact work/summary.md");
    out["scope"] = json!("Setup only. Sign-in, model access and execution are untested.");
    print_json("cpt.guide/1", &out);
    Ok(ExitCode::SUCCESS)
}

/// Authorize the actual proposed label, including changes made by connector setup.
pub(crate) fn label_authority(root: &Path, id: &str, preview: &str, env_session: Option<&str>) -> Result<(String, bool), CptError> {
    Ok(match cpt::label::narrows(root, id, preview)? {
        None => {
            let a = cpt::autonomy::Ask { decision: "label", compartment: id, subject: id, what: "narrow", ..Default::default() };
            let (by, rule) = person_or_rule("cpt label edit", &a, env_session, root, None)?;
            (by, !rule)
        }
        Some(wider) => {
            let a = cpt::autonomy::Ask { decision: "label", compartment: id, subject: id, what: "widen", ..Default::default() };
            let what = format!("cpt label edit that widens the label ({wider}; or cpt label propose {id}, for the person's one-word apply in cpt queue)");
            (person_or_rule(&what, &a, env_session, root, None)?.0, true)
        }
    })
}
