use crate::*;

/// `cpt update`: new builds of cpt, of a kit's programs or of a tool, installed by the person
/// or a live `update` rule, checked and put back by themselves (cpt::update).
pub(crate) fn update_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt update installs outside the sessions: a session never does it"));
    }
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    let config = config_folder()?;
    // What it installs and how it checks it are used only as the person accepted them.
    cpt::ext::require(Some(&root), &config, &state, person(env_session))?;
    let updates = cpt::update::read(&config)?;
    match rest {
        [] | ["list"] => {
            print_json("cpt.updates/1", &json!({ "items": updates.iter().map(|u| cpt::update::status(&state, u)).collect::<Vec<_>>() }));
            Ok(ExitCode::SUCCESS)
        }
        ["run", name] => {
            let u = updates
                .iter()
                .find(|u| u.name == *name)
                .ok_or_else(|| CptError::from(format!("no update {name:?} in {}", config.join(cpt::update::FILE).display())))?;
            let v = update_run(&root, &config, &state, u, env_session)?;
            let put_back = v["put_back"] == true;
            print_json("cpt.update-run/1", &v);
            Ok(if put_back { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        _ => Err(usage_of(&[["update"].as_slice(), rest].concat())),
    }
}

/// One update: nothing while it is held; the build its provenance names, when that holds;
/// then who decides (the person, or a live rule naming it), and the install.
fn update_run(root: &Path, config: &Path, state: &Path, u: &cpt::update::Update, env_session: Option<&str>) -> Result<serde_json::Value, CptError> {
    // An install not settled yet is settled first, held or not: it may have to be put back.
    cpt::interrupt::listen();
    if let Some(v) = cpt::update::watch::settle(root, config, state, u)? {
        return Ok(v);
    }
    if let Some(h) = cpt::autonomy::held(state, &u.scopes())? {
        return Ok(json!({ "name": u.name, "skipped": format!("held: {} ({})", h.scope, h.reason) }));
    }
    let c = cpt::update::candidate(u)?;
    if let Err(why) = cpt::update::eligible(u, &c, cpt::clock::now_unix()) {
        return Ok(json!({ "name": u.name, "waiting": why, "commit": c.commit }));
    }
    if cpt::update::digest(&u.target)?.as_deref() == Some(c.sha256.as_str()) {
        return Ok(json!({ "name": u.name, "current": true, "sha256": c.sha256, "commit": c.commit }));
    }
    // A rule took this build in but for what the person was asked about: nothing more to do
    // until the person installs it (no loop's lock is taken to find that out again).
    if let Some(is_in) = cpt::update::waits_for_person(state, u, &c).filter(|_| !person(env_session)) {
        return Ok(json!({ "name": u.name, "current": is_in, "waits_for_person": true, "sha256": c.sha256, "commit": c.commit }));
    }
    let subject = format!("{}@{}", u.name, &c.sha256[..12]);
    let a = cpt::autonomy::Ask { decision: "update", compartment: "*", subject: &subject, what: &u.name, ..Default::default() };
    let (by, rule) = person_or_rule("cpt update run", &a, env_session, root, None)?;
    let v = cpt::update::install(root, config, state, u, &c, &by, rule)?;
    if v["installed"] != true || u.watch == 0 {
        return Ok(v);
    }
    cpt::diag::note("update.watch", format!("{} is in; its loops are watched for up to {}s (stopped, the next run goes on)", u.name, u.watch));
    let Some(mut w) = cpt::update::watch::settle(root, config, state, u)? else { return Ok(v) };
    for k in ["asked", "foreseen"] {
        if !v[k].is_null() {
            w[k] = v[k].clone();
        }
    }
    Ok(w)
}
