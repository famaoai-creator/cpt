//! `cpt def`: a compartment's typed definitions.

use crate::*;

/// `cpt def`: a compartment's typed definitions. Adding, changing and removing one is the
/// person's, or a live `define` rule's for that compartment; a session reads its own
/// compartment's (and common's) only.
pub(crate) fn def_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use cpt::defs;
    let verb = rest.first().copied().unwrap_or("list");
    let rest = rest.get(1..).unwrap_or_default();
    let mut words: Vec<&str> = Vec::new();
    let mut flags: Vec<(&str, &str)> = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.strip_prefix("--") {
            Some(f) => flags.push((f, it.next().copied().ok_or_else(|| format!("--{f} needs a value"))?)),
            None => words.push(*a),
        }
    }
    let allowed: &[&str] = match verb {
        "list" => &["type"],
        "change" => &["was"],
        _ => &[],
    };
    if let Some((f, _)) = flags.iter().find(|(f, _)| !allowed.contains(f)) {
        return Err(format!("cpt def {verb} takes no --{f}; {}", usage_of(&["def", verb])).into());
    }
    let one = |k: &str| flags.iter().rev().find(|(f, _)| *f == k).map(|(_, v)| *v);
    let root = root_of(None, cwd)?;
    let in_session = env_session.is_some_and(|s| !s.is_empty()) || under_a_session();
    // The person, or a live `define` rule for the compartment; never a session, which is told
    // so before cpt reads any file for it.
    let decide = |c: &cpt::CompartmentId, subject: &str, what: &str| -> Result<String, CptError> {
        if in_session {
            return Err(CptError::people_only(format!("cpt def {verb} is for a person at a terminal, outside cpt run: a session never does it")));
        }
        let subject = format!("{c}:{subject}");
        let a = cpt::autonomy::Ask { decision: defs::ACCESS, compartment: c.as_str(), subject: &subject, what, ..Default::default() };
        person_or_rule(&format!("cpt def {verb}"), &a, env_session, &root, None).map(|(by, _)| by)
    };
    let id = |s: &str| cpt::CompartmentId::new(s);
    match (verb, words.as_slice()) {
        ("add" | "change", [c, file]) => {
            let c = id(c)?;
            if in_session {
                return Err(CptError::people_only(format!("cpt def {verb} is for a person at a terminal, outside cpt run: a session never does it")));
            }
            let text = defs::read_source(&root, &c, Path::new(file), cwd)?;
            let h = defs::check(&text)?;
            let config = config_dir().ok_or("HOME is not set")?;
            let state = state_dir().ok_or("HOME is not set")?;
            defs::filtered(&root, &config, &state, &c, Path::new(file), &text)?;
            let by = decide(&c, &format!("{}/{}", h.kind, h.name), &format!("def {verb}"))?;
            let how = if verb == "add" { defs::Put::Add } else { defs::Put::Change { was: one("was") } };
            print_json("cpt.def/1", &defs::put(&root, &c, &text, how, &by)?);
            Ok(ExitCode::SUCCESS)
        }
        ("remove", [c, kind, name]) => {
            let c = id(c)?;
            let by = decide(&c, &format!("{kind}/{name}"), "def remove")?;
            print_json("cpt.def/1", &defs::remove(&root, &c, kind, name, &by)?);
            Ok(ExitCode::SUCCESS)
        }
        ("list", [] | [_]) | ("show", [_, _, _]) => {
            // A session reads its own compartment's definitions and common's; outside sessions
            // (the person, a program) every compartment's.
            let asked = words.first().map(|c| id(c)).transpose()?;
            let readable = if in_session {
                let own = hook::session_for(env_session, cwd)?.ok_or("cpt def: a session reads its own compartment's definitions; this one has none")?;
                if let Some(c) = asked.as_ref().filter(|c| **c != own && !c.is_common()) {
                    return Err(CptError::refused(format!("a session of {own} may not read {c}'s definitions: it reads its own and common's")));
                }
                let mut v = vec![own];
                v.extend(cpt::run::compartments(&root)?.into_iter().map(|(c, _)| c).filter(|c| c.is_common()));
                Some(v)
            } else {
                None
            };
            if verb == "show" {
                let c = asked.expect("a compartment");
                print_json("cpt.def-show/1", &defs::show(&root, &c, words[1], words[2])?);
                return Ok(ExitCode::SUCCESS);
            }
            let scope: Option<Vec<cpt::CompartmentId>> = match (asked, readable) {
                (Some(c), _) => Some(vec![c]),
                (None, r) => r,
            };
            if let Some(c) = scope.iter().flatten().find(|c| !cpt::run::compartments(&root).is_ok_and(|all| all.iter().any(|(x, _)| x == *c))) {
                return Err(CptError::not_found(format!("no compartment '{c}'")));
            }
            print_json("cpt.def-list/1", &json!({ "items": defs::list(&root, scope.as_deref(), one("type"))? }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["def", verb])),
    }
}
