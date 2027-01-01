//! `cpt backup`: a compartment's generations at a place outside the tree, and the audit
//! log copied beside them (see `cpt::backup`).

use crate::*;

pub(crate) fn backup_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt backup is for a person, or a program outside sessions: a session never backs a compartment up"));
    }
    match rest {
        ["plan", c, to] => {
            let c = cpt::CompartmentId::new(c)?;
            let root = root_of(None, cwd)?;
            let (config, state) = (config_folder()?, state_dir());
            let folders = cpt::backup::Folders { config: Some(&config), state: state.as_deref() };
            let p = cpt::backup::plan(&root, folders, &c, to, &cpt::clock::today(&root)?, true)?;
            print_json(cpt::backup::PLAN_SCHEMA, &serde_json::to_value(&p).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        ["pack", c, to] => {
            let c = cpt::CompartmentId::new(c)?;
            let root = root_of(None, cwd)?;
            let accepted = files_accepted(Some(&root), &config_folder()?, &state_folder()?, env_session)?;
            let p = backup_pack(&root, &c, to, Some(env_session), &accepted)?;
            print_json("cpt.backup-pack/1", &serde_json::to_value(&p).map_err(|e| e.to_string())?);
            if !p.refused.is_empty() {
                cpt::diag::warn("backup.refused", format!("{} file(s) stayed out: see refused", p.refused.len()));
            }
            Ok(ExitCode::SUCCESS)
        }
        ["verify", dir] => {
            let dir = cwd.join(dir);
            let v = cpt::backup::verify(&dir, root_of(None, cwd).ok().as_deref())?;
            print_json("cpt.backup-verify/1", &serde_json::to_value(&v).map_err(|e| e.to_string())?);
            Ok(if v.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["list", c @ ..] if c.len() <= 1 => {
            let root = root_of(None, cwd)?;
            let c = c.first().map(|c| cpt::CompartmentId::new(c)).transpose()?;
            print_json("cpt.backups/1", &serde_json::Value::Array(cpt::backup::list(&root, c.as_ref())?));
            Ok(ExitCode::SUCCESS)
        }
        ["audit", to] => {
            let root = root_of(None, cwd)?;
            let accepted = files_accepted(Some(&root), &config_folder()?, &state_folder()?, env_session)?;
            let r = backup_audit(&root, to, Some(env_session), &accepted)?;
            print_json("cpt.backup-audit/1", &serde_json::to_value(&r).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&[&["backup"], rest].concat())),
    }
}

/// Whether a pack keeps claims out of what a rule backs up.
fn rules_want_owner_consent() -> Result<bool, CptError> {
    let config = config_folder()?;
    Ok(cpt::autonomy::load(&config)?.rules.iter().any(|r| r.covers("backup") && r.requires_owner_consent.is_some()))
}

/// Make a generation of `c` at its place `to`: decided by the person or a `backup` rule.
/// `env_session`: `None` for cpt itself (the tick), where only a rule decides, and a claim
/// counts only if no pack wants the owner's consent.
pub(crate) fn backup_pack(
    root: &Path,
    c: &cpt::CompartmentId,
    to: &str,
    env_session: Option<Option<&str>>,
    accepted: &cpt::ext::Accepted,
) -> Result<cpt::backup::Packed, CptError> {
    let config = config_folder()?;
    let today = cpt::clock::today(root)?;
    let claims = env_session.is_some() || !rules_want_owner_consent()?;
    let state = state_dir();
    let plan = cpt::backup::plan(root, cpt::backup::Folders { config: Some(&config), state: state.as_deref() }, c, to, &today, claims)?;
    let include: Vec<String> = plan.include.iter().filter_map(|p| serde_json::to_value(p).ok()?.as_str().map(str::to_owned)).collect();
    let subject = format!("{c}->{to}");
    let a = cpt::autonomy::Ask {
        decision: "backup",
        compartment: c.as_str(),
        subject: &subject,
        what: "backup",
        to: Some(to),
        include,
        files: Some(plan.files.len() as u32),
        refused: Some(plan.refused.len() as u32),
        owner_consent: plan.owner_consent,
        claimed: Some(plan.claimed as u32),
        memory: plan.memory,
        put: plan.put.as_deref(),
        ..Default::default()
    };
    let by = match env_session {
        Some(s) => person_or_rule("cpt backup pack", &a, s, root, None)?.0,
        None => by_rule("cpt backup pack", &a, root, None)?,
    };
    cpt::backup::pack(root, &plan, &by, accepted)
}

/// Copy the audit log to the operator's place `to` (`<config>/backup.toml`): decided by the
/// person or a `backup` rule for the whole tree (`compartment = "*"`). `_accepted`: the file
/// that says where the log goes was checked.
pub(crate) fn backup_audit(
    root: &Path,
    to: &str,
    env_session: Option<Option<&str>>,
    _accepted: &cpt::ext::Accepted,
) -> Result<cpt::backup::AuditCopied, CptError> {
    let config = config_folder()?;
    let places = cpt::backup::audit_places(&config)?;
    let place = places.get(to).ok_or_else(|| {
        CptError::not_found(format!(
            "no [audit.{to}] in {} (it has: {})",
            config.join(cpt::backup::CONFIG_FILE).display(),
            places.keys().cloned().collect::<Vec<_>>().join(", ")
        ))
    })?;
    let a =
        cpt::autonomy::Ask { decision: "backup", compartment: "*", subject: "audit", what: "backup", to: Some(to), owner_consent: true, ..Default::default() };
    let by = match env_session {
        Some(s) => person_or_rule("cpt backup audit", &a, s, root, None)?.0,
        None => by_rule("cpt backup audit", &a, root, None)?,
    };
    cpt::backup::audit_copy(root, to, &place.path, &by)
}

/// The tick's backups: each place whose `every` has passed since its last generation, where
/// a backup rule covers its compartment, and each audit place once a day, where a backup rule
/// covers the whole tree. Only rules decide; without a rule nothing is tried. Uses the
/// compartment folders of a walk the caller already made; each label is read again before
/// its backup places are used.
pub(crate) fn backups_tick_in(
    root: &Path,
    policy: &cpt::autonomy::Policy,
    now: i64,
    accepted: &cpt::ext::Accepted,
    scan: &cpt::run::CompartmentScan,
) -> Result<Vec<serde_json::Value>, CptError> {
    let mut done = Vec::new();
    let covered = |c: &str| policy.rules.iter().any(|r| r.covers("backup") && (r.rule.compartment == "*" || r.rule.compartment == c));
    for (c, dir) in scan.dirs() {
        let text = match cpt::label::read_text(dir) {
            Ok(t) => t,
            // Too long to read is said, not passed over as a compartment without backups.
            Err(e) if cpt::label::too_large(&e) => {
                if covered(c.as_str()) {
                    done.push(json!({ "decision": "backup", "compartment": c, "not_done": e.to_string() }));
                }
                continue;
            }
            Err(_) => String::new(),
        };
        let Ok(label) = cpt::Label::parse(&text) else { continue };
        let Ok(current) = cpt::intake::compartment_here(root, dir, c) else { continue };
        if current.label != label || label.status != cpt::label::Status::Active || !covered(c.as_str()) {
            continue;
        }
        let lines = cpt::backup::list(root, Some(c))?;
        for (to, place) in &label.backup {
            let Some(every) = place.every.as_deref().and_then(|e| cpt::backup::every_secs(e).ok()) else { continue };
            let last = cpt::backup::last_at(&lines, to);
            if last.is_some_and(|t| now - t < every) {
                continue;
            }
            match backup_pack(root, c, to, None, accepted) {
                Ok(p) => done.push(json!({ "decision": "backup", "compartment": c, "to": to, "id": p.id, "refused": p.refused.len(), "removed": p.removed })),
                Err(e) => done.push(json!({ "decision": "backup", "compartment": c, "to": to, "not_done": e.to_string() })),
            }
        }
    }
    // A folder whose label does not parse is no compartment above, so nothing of it was
    // backed up: said here, where a rule backs anything up, not passed over.
    if policy.rules.iter().any(|r| r.covers("backup")) {
        for (folder, why) in scan.broken_labels_now(root) {
            done.push(json!({ "decision": "backup", "folder": folder, "not_done": format!("its label does not read, so nothing of it is backed up: {why}") }));
        }
    }
    let config = config_folder()?;
    let whole_tree = policy.rules.iter().any(|r| r.covers("backup") && r.rule.compartment == "*");
    let lines = cpt::backup::list_audit(root)?;
    for to in cpt::backup::audit_places(&config)?.keys().filter(|_| whole_tree) {
        let last = lines.iter().rev().find(|l| l["to"] == to.as_str()).and_then(|l| l["time"].as_str().and_then(cpt::clock::parse));
        if last.is_some_and(|t| now - t < 86_400) {
            continue;
        }
        match backup_audit(root, to, None, accepted) {
            Ok(r) => done.push(json!({ "decision": "backup", "audit": to, "lines": r.lines, "copied": r.copied.len() })),
            Err(e) => done.push(json!({ "decision": "backup", "audit": to, "not_done": e.to_string() })),
        }
    }
    Ok(done)
}
