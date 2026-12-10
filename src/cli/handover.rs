//! `cpt handover`: a compartment's things handed to a place outside the tree (see `cpt::handover`).

use crate::*;

pub(crate) fn handover_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt handover is for a person, or a program outside sessions: a session never hands a compartment over"));
    }
    match rest {
        ["plan", c, to] => {
            let c = cpt::CompartmentId::new(c)?;
            let root = root_of(None, cwd)?;
            let (config, state) = (config_dir().ok_or("HOME is not set")?, state_dir().ok_or("HOME is not set")?);
            let p = cpt::handover::plan(&root, Some((&config, &state)), &c, to)?;
            print_json(cpt::handover::PLAN_SCHEMA, &serde_json::to_value(&p).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        ["pack", c, to] => {
            let c = cpt::CompartmentId::new(c)?;
            let root = root_of(None, cwd)?;
            let p = handover_pack(&root, &c, to, Some(env_session))?;
            print_json("cpt.handover-pack/1", &serde_json::to_value(&p).map_err(|e| e.to_string())?);
            if !p.refused.is_empty() {
                eprintln!("cpt: {} file(s) stayed: see refused", p.refused.len());
            }
            Ok(ExitCode::SUCCESS)
        }
        ["verify", dir] => {
            let dir = cwd.join(dir);
            let v = cpt::handover::verify(&dir, root_of(None, cwd).ok().as_deref())?;
            print_json("cpt.handover-verify/1", &serde_json::to_value(&v).map_err(|e| e.to_string())?);
            Ok(if v.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["list", c @ ..] if c.len() <= 1 => {
            let root = root_of(None, cwd)?;
            let c = c.first().map(|c| cpt::CompartmentId::new(c)).transpose()?;
            print_json("cpt.handovers/1", &serde_json::Value::Array(cpt::handover::list(&root, c.as_ref())?));
            Ok(ExitCode::SUCCESS)
        }
        ["ack", id] => {
            let root = root_of(None, cwd)?;
            let p = cpt::handover::packed(&root, id)?;
            let (c, to) = (p["compartment"].as_str().unwrap_or_default(), p["to"].as_str().unwrap_or_default());
            let a = cpt::autonomy::Ask { decision: "handover", compartment: c, subject: id, what: "ack", to: Some(to), ..Default::default() };
            let (by, _) = person_or_rule("cpt handover ack", &a, env_session, &root, None)?;
            let fresh = cpt::handover::ack(&root, id, &by)?;
            print_json("cpt.handover-ack/1", &json!({ "id": id, "compartment": c, "to": to, "recorded": fresh, "by": by }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&[&["handover"], rest].concat())),
    }
}

/// Make a bundle of `c` to its place `to`: decided by the person or a `handover` rule (with
/// its keys reading what goes). `env_session`: `None` for cpt itself (the tick), where only
/// a rule decides.
pub(crate) fn handover_pack(root: &Path, c: &cpt::CompartmentId, to: &str, env_session: Option<Option<&str>>) -> Result<cpt::handover::Packed, CptError> {
    let (config, state) = (config_dir().ok_or("HOME is not set")?, state_dir().ok_or("HOME is not set")?);
    let plan = cpt::handover::plan(root, Some((&config, &state)), c, to)?;
    let include: Vec<String> = plan.include.iter().filter_map(|p| serde_json::to_value(p).ok()?.as_str().map(str::to_owned)).collect();
    let subject = format!("{c}->{to}");
    let a = cpt::autonomy::Ask {
        decision: "handover",
        compartment: c.as_str(),
        subject: &subject,
        what: "handover",
        to: Some(to),
        include,
        files: Some(plan.files.len() as u32),
        refused: Some(plan.refused.len() as u32),
        ..Default::default()
    };
    let task = key_task_files(&cpt::handover::key_files(root, &plan)?, &format!("they are handed over outside the tree, to the place '{to}'"));
    let by = match env_session {
        Some(s) => person_or_rule("cpt handover pack", &a, s, root, Some((c, task)))?.0,
        None => by_rule("cpt handover pack", &a, root, Some((c, task)))?,
    };
    cpt::handover::pack(root, &plan, &by)
}
