//! `cpt connectors`: MCP servers found on this machine, and the connectors of a sign-in.

use crate::*;

mod setup;

/// `cpt connectors`: the MCP servers the LLMs on this machine are connected to.
pub(crate) fn connectors_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if let [action @ ("setup" | "add" | "remove" | "status" | "doctor" | "repair" | "sync" | "discover"), compartment, args @ ..] = rest {
        operator_program("cpt connectors setup", env_session)?;
        return setup::run(action, compartment, args, cwd);
    }
    let home = cpt_client::env::home().ok_or("HOME is not set")?;
    let config = config_folder()?;
    let defined = cpt::connect::Connections::load(&config)?;
    let labels: Vec<(cpt::CompartmentId, cpt::label::Label)> = match find_root(cwd) {
        Some(root) => {
            let mut labels = Vec::new();
            for (id, dir) in cpt::run::compartments(&root)? {
                match cpt::label::read_text(&dir) {
                    Ok(t) => labels.extend(cpt::label::Label::parse(&t).ok().map(|l| (id, l))),
                    // Not passed over: what it allows would be missing from the answer.
                    Err(e) if cpt::label::too_large(&e) => return Err(e.to_string().into()),
                    Err(_) => {}
                }
            }
            labels
        }
        None => Vec::new(),
    };
    let allowed_by = |name: &str| -> Vec<String> {
        labels.iter().filter(|(_, l)| l.allow.iter().any(|a| cpt::label::covers(a, name))).map(|(id, _)| id.to_string()).collect()
    };
    match rest {
        [] | ["detect"] => {
            if env_session.is_some() {
                return Err("cpt connectors reads the person's own LLM settings: run it outside cpt run".into());
            }
            let found = cpt::mcp_find::local(&home, Some(cwd));
            let mut missing = String::new();
            let mut secrets = Vec::new();
            let rows: Vec<_> = found
                .iter()
                .map(|f| {
                    // The name it is suggested under (renamed if built-in or clashing), and
                    // whether connections.toml itself defines it.
                    let conn = f.allow_name.clone();
                    let known = defined.defines(&conn);
                    if !known && !missing.contains(&format!("[{conn}]")) {
                        missing.push_str(&f.connection);
                        missing.push('\n');
                        secrets.extend(f.secrets.iter().cloned());
                    }
                    json!({ "found": f, "allow_name": conn, "defined_in_connections": known, "allowed_by": allowed_by(&conn) })
                })
                .collect();
            print_json("cpt.connectors/1", &json!(rows));
            if !missing.is_empty() {
                missing_note(&config, &missing);
                if !secrets.is_empty() {
                    let compartments: Vec<String> = labels.iter().filter(|(id, _)| !id.is_common()).map(|(id, _)| id.to_string()).collect();
                    let compartment = if compartments.len() == 1 { compartments[0].clone() } else { "<compartment>".to_owned() };
                    let sets: String = secrets.iter().map(|s| format!("\n  cpt secret set {compartment} {s}")).collect();
                    cpt::diag::note(
                        "connectors.missing",
                        format!("and store their secrets for each compartment that uses them (a person, at a terminal):{sets}"),
                    );
                    if compartments.len() > 1 {
                        cpt::diag::note("connectors.missing", format!("  (compartments here: {})", compartments.join(", ")));
                    }
                }
            }
        }
        [kind, compartment] if cpt::hosted::of_allow(kind).is_some_and(|(_, h)| h.kind == *kind) => {
            // The connectors an agent's own sign-in reaches (claude-ai, chatgpt), as its adapter
            // lists them: no model is used.
            let (adapter, h) = cpt::hosted::of_allow(kind).expect("matched");
            let id = cpt::CompartmentId::new(compartment)?;
            known_compartment(id.as_str(), cwd)?;
            if let Some(own) = env_session.filter(|s| *s != id.as_str()) {
                return Err(format!("a session of '{own}' sees only its own compartment's connectors").into());
            }
            let state = state_folder()?;
            let cpt::hosted::Answer::Connectors { connectors } = cpt::hosted::Use::open(adapter, &state, &id)?.run(&cpt::hosted::Op::List)? else {
                return Err("the sign-in did not list its connectors".into());
            };
            let llm = adapter.describe().name;
            let label = labels.iter().find(|(c, _)| c == &id).map(|(_, l)| l.allow.clone()).unwrap_or_default();
            let llm_ok = label.contains(&llm);
            let rows: Vec<_> = connectors
                .into_iter()
                .map(|k| {
                    let allowed = label.iter().any(|a| cpt::label::covers(a, &k.allow));
                    json!({ "connector": k.name, "allow_name": k.allow, "connected": k.connected, "allowed_here": allowed,
                            "usable_here": k.connected && allowed && llm_ok,
                            "missing": if allowed && !llm_ok { json!([llm]) } else { json!([]) },
                            "vendor_own": k.vendor_own })
                })
                .collect();
            print_json(&format!("cpt.connectors-{}/1", h.kind), &json!({ "compartment": id, "items": rows }));
        }
        _ => return Err(usage_of(&[["connectors"].as_slice(), rest].concat())),
    }
    Ok(ExitCode::SUCCESS)
}

/// Says what to add to the connections file for what was found and is not defined there:
/// `missing` is the text to add, each definition ending in a blank line.
pub(crate) fn missing_note(config: &Path, missing: &str) {
    let file = config.join(cpt::connect::CONNECTIONS_FILE);
    let add = missing.strip_suffix('\n').unwrap_or(missing);
    cpt::diag::note("connectors.missing", format!("to use these, add to {} and name them in a label's allow:\n\n{add}", file.display()));
}
