//! `cpt talk`: sessions talking to each other.

use crate::*;

/// `cpt talk`: see [`cpt::talk`].
pub(crate) fn talk_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use std::collections::BTreeMap;
    if env_session.is_some() {
        return Err(CptError::people_only("cpt talk starts agents; a session (CPT_SESSION is set) does not start others"));
    }
    let usage = "usage: cpt talk --member <name>=<llm> --member <name>=<llm> [--model|--effort|--role|--resume <name>=<value>] \
                 [--order a,b] [--turns N] [--until <text>] [--stdin] [--ref <id>] [--carries <owner>:<agreement>]... <topic>...";
    let mut members: Vec<(String, String)> = Vec::new();
    let mut per: BTreeMap<&str, BTreeMap<String, String>> = BTreeMap::new();
    let (mut order, mut turns, mut until, mut stdin, mut rest) = (None, 6usize, None, false, args);
    let (mut ext_ref, mut carries): (Option<&str>, Vec<String>) = (None, Vec::new());
    let pair = |s: &str| -> Result<(String, String), String> {
        s.split_once('=')
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .filter(|(a, b)| !a.is_empty() && !b.is_empty())
            .ok_or_else(|| format!("'{s}': give <name>=<value>"))
    };
    loop {
        match rest {
            ["--member", m, tail @ ..] => (members, rest) = ([members, vec![pair(m)?]].concat(), tail),
            [flag @ ("--model" | "--effort" | "--role" | "--resume"), v, tail @ ..] => {
                let (name, value) = pair(v)?;
                per.entry(&flag[2..]).or_default().insert(name, value);
                rest = tail;
            }
            ["--order", o, tail @ ..] => (order, rest) = (Some(o.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect::<Vec<_>>()), tail),
            ["--turns", n, tail @ ..] => (turns, rest) = (n.parse().map_err(|_| format!("--turns {n}: give a number"))?, tail),
            ["--until", u, tail @ ..] => (until, rest) = (Some(*u), tail),
            ["--stdin", tail @ ..] => (stdin, rest) = (true, tail),
            ["--ref", r, tail @ ..] => (ext_ref, rest) = (Some(*r), tail),
            ["--carries", c, tail @ ..] => (carries, rest) = ([carries, vec![c.to_string()]].concat(), tail),
            _ => break,
        }
    }
    if rest.is_empty() || rest.first().is_some_and(|a| a.starts_with("--")) {
        return Err(CptError::usage(usage));
    }
    if turns == 0 || turns > 100 {
        return Err("--turns: from 1 to 100".into());
    }
    let topic = rest.join(" ");
    for (k, m) in &per {
        if let Some(n) = m.keys().find(|n| !members.iter().any(|(x, _)| x == *n)) {
            return Err(format!("--{k} {n}=...: no member '{n}'").into());
        }
    }
    let config = config_folder()?;
    let state = state_dir();
    let connections = cpt::connect::Connections::load(&config)?;
    let here = locate(cwd, cwd)?;
    let cpt::locate::Location::Compartment { label, .. } = here.location else {
        return Err(format!("{} is not inside a compartment", cwd.display()).into());
    };
    let allowed = connections.resolve(&label)?;
    let exe = cpt::ask::exe()?;
    let get = |k: &str, name: &str| per.get(k).and_then(|m| m.get(name)).map(String::as_str);
    let mut adapters = Vec::new();
    for (name, llm) in &members {
        let kind = allowed
            .iter()
            .find(|(n, k)| n == llm && matches!(k, cpt::connect::Kind::Llm { .. }))
            .map(|(_, k)| k.clone())
            .ok_or_else(|| CptError::refused(format!("member '{name}': the compartment allows no LLM '{llm}'")))?;
        let adapter = cpt::adapter::resolve(&kind, &config)?;
        if adapter.ask(None).is_none() {
            return Err(format!("member '{name}': cpt does not drive {} turn by turn yet", adapter.describe().display).into());
        }
        adapters.push(adapter);
    }
    let list: Vec<cpt::talk::Member> = members
        .iter()
        .zip(&adapters)
        .map(|((name, llm), adapter)| cpt::talk::Member {
            name: name.clone(),
            role: get("role", name).map(|r| if label.role.contains_key(r) { format!("{r} (a role of the label: its rules hold)") } else { r.to_owned() }),
            request: cpt::ask::Request {
                cpt_exe: &exe,
                cwd,
                llm: Some(llm),
                model: get("model", name),
                effort: get("effort", name),
                // A part that names a role of the label starts the member as that role.
                role: get("role", name).filter(|r| label.role.contains_key(*r)),
                ext_ref,
                carries: &carries,
                adapter: &**adapter,
                resume: get("resume", name),
                tasks: &[],
                turn_timeout: std::time::Duration::from_secs(600),
                state_dir: state.as_deref(),
                peer_of: None,
                delegated_by: None,
                cancel: None,
            },
        })
        .collect();
    // A signal from here on ends the turn, stops every member (all at once) and records
    // their ends; what was said so far is reported, and cpt exits 130.
    cpt::interrupt::listen();
    let mut talk = cpt::talk::Talk::open(&topic, list, cwd)?;
    cpt::diag::note("talk.open", format!("{} with {}", talk.id, talk.members().join(", ")));
    if !stdin {
        let order = order.unwrap_or_else(|| members.iter().map(|(n, _)| n.clone()).collect());
        let (report, stopped) = cpt::talk::run(talk, &order, turns, until)?;
        let failed = report.said.iter().any(|s| s.error.is_some());
        let mut v = json!(report);
        v["stopped"] = json!(stopped);
        v["schema"] = json!("cpt.talk/1");
        if let Some(r) = ext_ref {
            v["ref"] = json!(r);
        }
        // What any member took in: the talk's words may carry it.
        let all: cpt::origin::Origin = v["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| serde_json::from_value::<cpt::origin::Origin>(m["facts"]["derived_from"].clone()).ok())
            .flatten()
            .collect();
        v["derived_from"] = json!(all);
        print_json("cpt.talk/1", &v);
        return Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS });
    }
    // A program runs the talk: one JSON line in per turn, one out. A line over the limit ends
    // the talk (its members closed) with that error.
    let mut out = std::io::stdout();
    let mut input = cpt::stdio_rpc::Reader::stdin();
    let mut failed = None;
    loop {
        let line = match input.wait() {
            Ok(l) => String::from_utf8_lossy(&l).into_owned(),
            Err(cpt::stdio_rpc::Failure::Ended) => break,
            Err(f) => {
                failed = Some(f.input_text());
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                writeln!(out, "{}", json!({ "error": format!("not JSON: {e}") })).ok();
                continue;
            }
        };
        if v["end"] == true {
            break;
        }
        let reply = match v["to"].as_str() {
            Some(to) => talk.speak(to, v["note"].as_str()).map(|s| json!(s)).unwrap_or_else(|e| json!({ "error": e })),
            None => json!({ "error": "give \"to\": a member, or \"end\": true" }),
        };
        writeln!(out, "{reply}").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
    }
    let report = talk.close()?;
    writeln!(out, "{}", json!({ "done": report })).map_err(|e| e.to_string())?;
    match failed {
        Some(e) => Err(e.into()),
        None => Ok(ExitCode::SUCCESS),
    }
}
