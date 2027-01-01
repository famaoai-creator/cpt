//! `cpt restore` and `cpt audit restore`: a backup generation, or the audit log's copy, put
//! back into the tree (see `cpt::restore`).

use crate::*;

const USAGE: &str = "usage: cpt restore [plan] <generation> [--as <name> | --missing | --replace]";

/// The generation and the way it goes back. Without a way: `--as <generation>` (a new
/// compartment, the one it was made of untouched).
fn parse(rest: &[&str]) -> Result<(String, cpt::restore::Mode), CptError> {
    match rest {
        [g] => Ok(((*g).to_owned(), cpt::restore::Mode::As(cpt::CompartmentId::new(g)?))),
        [g, "--as", n] => Ok(((*g).to_owned(), cpt::restore::Mode::As(cpt::CompartmentId::new(n)?))),
        [g, "--missing"] => Ok(((*g).to_owned(), cpt::restore::Mode::Missing)),
        [g, "--replace"] => Ok(((*g).to_owned(), cpt::restore::Mode::Replace)),
        _ => Err(CptError::usage(USAGE)),
    }
}

pub(crate) fn restore_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt restore is for a person, or a program outside sessions: a session never restores a compartment"));
    }
    let root = root_of(None, cwd)?;
    let today = cpt::clock::today(&root)?;
    let (config, state) = (config_dir(), state_dir());
    let folders = cpt::backup::Folders { config: config.as_deref(), state: state.as_deref() };
    if let ["plan", more @ ..] = rest {
        let (g, mode) = parse(more)?;
        let p = cpt::restore::plan(&root, folders, &g, &mode, &today)?;
        print_json(cpt::restore::PLAN_SCHEMA, &serde_json::to_value(&p).map_err(|e| e.to_string())?);
        return Ok(ExitCode::SUCCESS);
    }
    let (g, mode) = parse(rest)?;
    let p = cpt::restore::plan(&root, folders, &g, &mode, &today)?;
    let accepted = match (p.mode, &config, &state) {
        ("replace", Some(config), Some(state)) => Some(files_accepted(Some(&root), config, state, env_session)?),
        _ => None,
    };
    let by = decide(&root, &p, &today, env_session)?;
    let r = cpt::restore::restore(&root, folders, &p, &by, accepted.as_ref())?;
    print_json(cpt::restore::SCHEMA, &serde_json::to_value(&r).map_err(|e| e.to_string())?);
    if !r.refused.is_empty() {
        cpt::diag::warn("restore.refused", format!("{} part(s) stayed out: see refused", r.refused.len()));
    }
    if !r.secrets.is_empty() {
        cpt::diag::note("restore.secrets", format!("secrets are never backed up; set them again: {} (cpt secret set {} <name>)", r.secrets.join(", "), r.into));
    }
    if r.phase != cpt::expiry::Phase::Open {
        cpt::diag::warn(
            "restore.expired",
            format!(
                "'{}' is past its until ({}): the clock does not go back. Only the person, or a label rule with what = [\"widen\"], extends it",
                r.into,
                r.until.as_deref().unwrap_or("?")
            ),
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Who decides a restore: `--as` as a new compartment is made (the person, or a `new` rule);
/// `--missing` the person or a `restore` rule; `--replace`, and so reopening a closed
/// compartment, the person or a `restore` rule with `what = ["replace"]`.
fn decide(root: &Path, p: &cpt::restore::Plan, today: &str, env_session: Option<&str>) -> Result<String, CptError> {
    match p.mode {
        // It replaces what the compartment holds, and may open a closed one again: only a
        // restore rule that names it (what = ["replace"]) decides it for a program.
        "replace" => {
            let a = cpt::autonomy::Ask {
                decision: "restore",
                compartment: p.into.as_str(),
                subject: &p.generation,
                what: "replace",
                files: Some(p.place.len() as u32),
                refused: Some(p.refused.len() as u32),
                ..Default::default()
            };
            Ok(person_or_rule("cpt restore --replace", &a, env_session, root, None)?.0)
        }
        "as" => {
            let until_days = p.until.as_deref().and_then(|u| {
                let (t, d) = (cpt::clock::parse(today)?, cpt::clock::parse(u)?);
                Some(((d - t) / 86_400).max(0) as u32)
            });
            let a =
                cpt::autonomy::Ask { decision: "new", compartment: p.into.as_str(), subject: p.into.as_str(), what: "new", until_days, ..Default::default() };
            Ok(person_or_rule("cpt restore --as", &a, env_session, root, None)?.0)
        }
        _ => {
            let a = cpt::autonomy::Ask {
                decision: "restore",
                compartment: p.into.as_str(),
                subject: &p.generation,
                what: "restore",
                files: Some(p.place.len() as u32),
                refused: Some(p.refused.len() as u32),
                ..Default::default()
            };
            Ok(person_or_rule("cpt restore --missing", &a, env_session, root, None)?.0)
        }
    }
}

/// `cpt audit restore <place>`: the operator's copy of the audit log (`[audit.<place>]` of
/// `<config>/backup.toml`, or a folder) as the log of a new tree. Only the person: a rule's
/// decision is a row of the tree's log, and this tree has none yet to hold it (a tree with
/// one is refused), so no rule can answer for it.
pub(crate) fn audit_restore_cmd(place: &str, cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    if !person(env_session) {
        return Err(CptError::people_only(
            "cpt audit restore is for a person at a terminal: it gives a new tree its log, and a rule's decision would need that log to be recorded in",
        ));
    }
    let root = root_of(None, cwd)?;
    let by = cpt::work::actor(true, None);
    let config = config_folder()?;
    let from = cpt::backup::audit_folder(&config, place)?;
    let r = cpt::restore::audit_restore(&root, &from, &by)?;
    print_json("cpt.audit-restored/1", &serde_json::to_value(&r).map_err(|e| e.to_string())?);
    cpt::diag::note(
        "audit.restore",
        format!("the log goes on from the copy's last line ({} lines): what was recorded after it was copied is not here", r.lines),
    );
    Ok(ExitCode::SUCCESS)
}
