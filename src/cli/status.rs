//! `cpt status`: every check of the machine and the tree in one answer (see `cpt::status`).

use crate::*;

pub(crate) fn status_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // It names every compartment's loops, sources and places: not for one compartment's
    // session. When that cannot be told (the launches do not read: often the very fault
    // being looked for), only what names no compartment is said.
    let unclear = match session_evidence() {
        SessionEvidence::Outside if env_session.is_none() => None,
        SessionEvidence::Indeterminate(why) if env_session.is_none() => Some(why),
        _ => return Err(CptError::people_only("cpt status tells how the whole tree stands: it is for a person, or a program outside sessions")),
    };
    let (mut as_json, mut dir) = (false, None);
    for arg in rest {
        match *arg {
            "--json" => as_json = true,
            d if dir.is_none() && !d.starts_with('-') => dir = Some(d),
            _ => return Err(usage_of(&[&["status"], rest].concat())),
        }
    }
    // A folder named must be there; whether it is in a managed tree is one of the checks.
    let root = match dir {
        Some(d) => find_root(&cwd.join(d).canonicalize().map_err(|e| CptError::not_found(format!("{}: {e}", cwd.join(d).display())))?),
        None => find_root(cwd),
    };
    let now = cpt::clock::now_unix();
    let items = match unclear {
        None => cpt::status::items(root.as_deref(), config_dir().as_deref(), state_dir().as_deref(), now),
        Some(why) => cpt::status::items_unclear(root.as_deref(), why),
    };
    use std::io::IsTerminal;
    if as_json || !std::io::stdout().is_terminal() {
        print_json(cpt::status::SCHEMA, &cpt::status::report(root.as_deref(), &items, now));
    } else {
        print!("{}", cpt::status::text(&items));
    }
    Ok(if items.iter().all(|i| i.ok) { ExitCode::SUCCESS } else { ExitCode::from(1) })
}
