//! `cpt knowledge`: what the compartments know, shared and flagged.

use crate::*;

/// `cpt knowledge ...`.
pub(crate) fn knowledge_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["knowledge", "snapshot", args @ ..] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt knowledge snapshot is for an operator process"));
            }
            let selected = match args {
                [] => None,
                ["--note", owner, note] => Some((*owner, *note)),
                _ => return Err(CptError::usage("usage: cpt knowledge snapshot [--note <owner> <note>]")),
            };
            use std::io::Write;
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            cpt::knowledge::snapshot(&cwd, selected, |row| {
                serde_json::to_writer(&mut out, &row).map_err(|err| err.to_string())?;
                writeln!(out).map_err(|err| err.to_string())
            })?;
            out.flush().map_err(|err| err.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        ["knowledge", "recipe-observations", recipe, start, tail @ ..] => {
            if env_session.is_some() || under_a_session() {
                return Err("recipe observations are for an operator process".into());
            }
            let session = hook::session_for(None, &cwd)?;
            let place = cpt::work::place(session.as_ref(), &cwd)?;
            let cutoff = match tail {
                [] => None,
                [cutoff] => Some(cutoff.parse::<u64>().map_err(|_| "invalid cutoff sequence")?),
                _ => return Err("expected recipe@version <start-seq> [<cutoff-seq>]".into()),
            };
            let start = start.parse::<u64>().map_err(|_| "invalid start sequence")?;
            print_json("cpt.recipe-observations/1", &cpt::process_evidence::observations(&place, recipe, start, cutoff)?);
            Ok(ExitCode::SUCCESS)
        }
        ["knowledge", "measure-recipe", recipe] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("recipe measurement is for an operator process"));
            }
            let session = hook::session_for(None, &cwd)?;
            let place = cpt::work::place(session.as_ref(), &cwd)?;
            print_json("cpt.recipe-observations/1", &cpt::process_evidence::measure(&place, recipe)?);
            Ok(ExitCode::SUCCESS)
        }
        ["knowledge", "adopt-recipe", recipe, definition, evaluation, cutoff] => {
            let session = hook::session_for(None, &cwd)?;
            let place = cpt::work::place(session.as_ref(), &cwd)?;
            let by = knowledge_by("cpt knowledge adopt-recipe", "adopt", &place, recipe, env_session.as_deref())?;
            let cutoff = cutoff.parse::<u64>().map_err(|_| "invalid evaluation cutoff")?;
            print_json("cpt.recipe-adoption/1", &cpt::process_evidence::adopt(&place, recipe, definition, evaluation, cutoff, &by)?);
            Ok(ExitCode::SUCCESS)
        }
        ["knowledge", "used", work, criterion, owner, note, hash] => {
            let session = hook::session_for(env_session.as_deref(), &cwd)?;
            let place = cpt::work::place(session.as_ref(), &cwd)?;
            let by = knowledge_by("cpt knowledge used", "used", &place, &format!("{work}:{criterion}"), env_session.as_deref())?;
            let criterion = criterion.parse::<usize>().map_err(|_| "criterion must be an index")?;
            let receipt = cpt::knowledge::record_use(&place, work, criterion, owner, note, hash, &by)?;
            print_json("cpt.knowledge-use/1", &receipt);
            Ok(ExitCode::SUCCESS)
        }
        ["knowledge", rest @ ..] => {
            let root = root_of(None, &cwd)?;
            let state = state_dir().ok_or("HOME is not set")?;
            match rest {
                [] | ["list"] => {
                    // A session sees its own compartment's notes (and common's).
                    let own = env_session.as_deref().map(cpt::CompartmentId::new).transpose()?;
                    let mut v = cpt::knowledge::list(&root, None)?;
                    if let Some(own) = &own {
                        if let Some(a) = v["notes"].as_array_mut() {
                            a.retain(|n| n["compartment"] == own.as_str() || n["common"] == true);
                        }
                    }
                    let tree = cpt::store::tree_identity(&root)?;
                    v["proposed"] = json!(cpt::knowledge::proposals(&state)?
                        .into_iter()
                        .filter(|p| p.tree == tree && own.as_ref().is_none_or(|o| o == &p.compartment))
                        .collect::<Vec<_>>());
                    print_json("cpt.knowledge/1", &v);
                }
                ["health", more @ ..] => {
                    // A session counts its own compartment's use only; the person, every
                    // compartment's or the one named.
                    let own = env_session.as_deref().map(cpt::CompartmentId::new).transpose()?;
                    let named = match more {
                        [] => None,
                        ["--compartment", c] => Some(cpt::CompartmentId::new(c)?),
                        _ => return Err(usage_of(&["knowledge"])),
                    };
                    let scope: Vec<cpt::CompartmentId> = match (own, named) {
                        (Some(o), Some(n)) if o != n => return Err(format!("a session of '{o}' counts only its own compartment's use").into()),
                        (Some(o), _) => vec![o],
                        (None, Some(n)) => vec![n],
                        (None, None) => cpt::run::compartments(&root)?.into_iter().map(|(c, _)| c).filter(|c| !c.is_common()).collect(),
                    };
                    print_json("cpt.knowledge-health/1", &cpt::knowledge::health_with_proposals(&root, Some(&state), &scope, cpt::clock::now_unix())?);
                }
                ["promote", c, note, more @ ..] => {
                    let name = match more {
                        [] => None,
                        ["--as", n] => Some(*n),
                        _ => return Err(usage_of(&["knowledge"])),
                    };
                    let c = cpt::CompartmentId::new(c)?;
                    cpt::origin::check_disclosure(&root, &c).map_err(CptError::refused)?;
                    // Common knowledge is read by every compartment: a rule's keys, read-only roles
                    // of the compartment, read the note first and say it is not the compartment's alone.
                    let subject = format!("{c}:{note}");
                    let a = cpt::autonomy::Ask {
                        decision: "knowledge",
                        compartment: c.as_str(),
                        subject: &subject,
                        what: "promote",
                        to: Some("common"),
                        ..Default::default()
                    };
                    let task = format!("Read the note knowledge/{note} of this compartment. It is about to be made common: every other compartment's sessions will read it. Your verdict is OK only if it holds nothing that is this compartment's alone (names, figures, systems, customers, incidents, contracts); otherwise it is CONCERNS: say why.");
                    let (by, _) = person_or_rule("cpt knowledge promote", &a, env_session.as_deref(), &root, Some((&c, task)))?;
                    let config = config_dir().ok_or("HOME is not set")?;
                    print_json("cpt.knowledge-promote/1", &cpt::knowledge::promote(&root, &state, &config, &c, note, name, &by)?);
                }
                _ => return Err(usage_of(&["knowledge"])),
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}
