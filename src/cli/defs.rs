//! `cpt def`: a compartment's typed definitions.

use crate::*;

/// `cpt def`: a compartment's typed definitions. Adding, changing and removing one is the
/// person's, or a live `define` rule's for that compartment; a session reads its own
/// compartment's (and common's) only. Anyone may propose a change (a session for its own
/// compartment): it waits in the queue until the person, or a live `define` rule through
/// `cpt def apply`, applies it.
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
        "propose" => &["was", "why"],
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
        ("propose", [c, file]) => {
            let c = id(c)?;
            let by = if in_session {
                let own =
                    hook::session_for(env_session, cwd)?.ok_or("cpt def propose: a session proposes its own compartment's definitions; this one has none")?;
                if own != c {
                    return Err(CptError::refused(format!("a session of {own} proposes {own}'s definitions only, not {c}'s")));
                }
                // main has checked the launch key. Require a launch in this tree too.
                let run = std::env::var("CPT_RUN").unwrap_or_default();
                if run.is_empty() || !cpt::life::launch(&root, &run)?.is_some_and(|l| l.start["compartment"] == c.as_str()) {
                    return Err(CptError::refused("a session needs a cpt run launch in this tree to propose a definition".to_string()));
                }
                cpt::work::actor(false, Some(&run))
            } else {
                proposer(env_session)
            };
            let text = defs::proposal_source(&root, &c, Path::new(file), cwd, in_session)?;
            let why =
                one("why").filter(|w| !w.trim().is_empty()).ok_or("cpt def propose needs --why \"<one line>\": the person (or the rule's owner) reads it")?;
            let state = state_dir().ok_or("HOME is not set")?;
            let now = cpt::clock::now_unix();
            let p = cpt::proposal::propose_def(&root, &state, &c, &text, one("was"), why, &by, now)?;
            cpt::queue::sync(&root, &state, now)?;
            print_json("cpt.proposal/1", &serde_json::to_value(&p).map_err(|e| e.to_string())?);
            eprintln!("cpt: proposed as {}: it waits in cpt queue for the person's apply or reject (or cpt def apply by a define rule)", p.id);
            Ok(ExitCode::SUCCESS)
        }
        ("apply", [pid]) => {
            if in_session {
                return Err(CptError::people_only(
                    "cpt def apply is for a person at a terminal, or a program under a define rule, outside cpt run: a session never does it",
                ));
            }
            let state = state_dir().ok_or("HOME is not set")?;
            let config = config_dir().ok_or("HOME is not set")?;
            let tree = cpt::store::tree_identity(&root)?;
            let p = cpt::proposal::waiting(&state)?.into_iter().find(|p| p.tree == tree && p.id == *pid && p.what == cpt::proposal::What::Def).ok_or_else(
                || {
                    // The queue numbers its items q1, q2...; a proposal is p1, p2... and is
                    // named in its queue item's subject (proposal:p1).
                    let hint = if pid.starts_with('q') {
                        format!(": {pid} is a queue item; answer it with cpt queue answer {pid} apply, or give the proposal its subject names (proposal:pN)")
                    } else {
                        " (cpt queue lists them; the proposal is the pN in an item's subject proposal:pN)".to_string()
                    };
                    CptError::not_found(format!("no proposed definition {pid} waits in this tree{hint}"))
                },
            )?;
            let c = id(&p.compartment)?;
            let h = defs::check(&p.text)?;
            let verb = if p.base_sha256.is_empty() { "def add" } else { "def change" };
            let by = decide(&c, &format!("{}/{}", h.kind, h.name), verb)?;
            let v = cpt::proposal::decide(&root, &state, &config, pid, "apply", &by, &|_| false)?;
            cpt::queue::sync(&root, &state, cpt::clock::now_unix())?;
            let mut out = v["definition"].clone();
            out["proposal"] = json!(pid);
            print_json("cpt.def/1", &out);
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
