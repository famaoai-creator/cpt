//! `cpt secret` and `cpt tools`, and running a program with a compartment's secrets.

use crate::*;

/// Every secret `connections.toml` names, with the definitions that name it.
pub(crate) fn secret_uses(config: &Path) -> std::collections::BTreeMap<String, Vec<String>> {
    std::fs::read_to_string(config.join(cpt::connect::CONNECTIONS_FILE)).map(|t| cpt::connect::Connections::secret_uses(&t)).unwrap_or_default()
}

/// The allow list of compartment `id`'s label in the tree around `cwd` (empty if none is
/// found or it does not parse); a label too long to read is an error.
pub(crate) fn label_allow(id: &cpt::CompartmentId, cwd: &Path) -> Result<Vec<String>, String> {
    let Some(root) = find_root(cwd) else { return Ok(Vec::new()) };
    let Some((_, dir)) = cpt::run::compartments(&root).unwrap_or_default().into_iter().find(|(c, _)| c == id) else { return Ok(Vec::new()) };
    match cpt::label::read_text(&dir) {
        Ok(t) => Ok(cpt::label::Label::parse(&t).map(|l| l.allow).unwrap_or_default()),
        Err(e) if cpt::label::too_large(&e) => Err(e.to_string()),
        Err(_) => Ok(Vec::new()),
    }
}

/// The secrets compartment `id`'s allowed connections and channels need but it has not
/// stored, as `cpt secret list` rows them (name, used_by, set_with): the onboarding of a
/// compartment's credentials, shared with `cpt guide` and `cpt secret setup`.
pub(crate) fn secrets_missing(config: &Path, id: &cpt::CompartmentId, cwd: &Path) -> Result<Vec<serde_json::Value>, CptError> {
    let stored: Vec<String> = cpt::secrets::Store::indexed_items(config, id)?.into_iter().map(|i| i.name).collect();
    let uses = secret_uses(config);
    let allow = label_allow(id, cwd)?;
    let mut needed = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (secret, users) in &uses {
        let wanted: Vec<String> = users.iter().filter(|u| allow.iter().any(|a| cpt::label::covers(a, u))).cloned().collect();
        if !wanted.is_empty() && !stored.contains(secret) {
            needed.insert(secret.clone(), wanted);
        }
    }
    for (token, channels) in channel_uses(id, cwd) {
        if !stored.contains(&token) {
            needed.entry(token).or_default().extend(channels);
        }
    }
    let help = cpt::connect::Connections::load(config).map(|c| c.secret_help).unwrap_or_default();
    // Help sends the person to a page: not before the change that wrote it is accepted.
    let accepted = needed.keys().any(|n| help.contains_key(n)) && cpt::ext::preview(config, &state_folder()?)?.accepted;
    Ok(needed
        .into_iter()
        .map(|(name, users)| {
            let mut row = json!({"compartment":id,"name":name,"used_by":users,"set_with":format!("cpt secret set {id} {name}")});
            match help.get(&name) {
                Some(h) if accepted => row["help"] = json!({ "url": h.url, "host": h.host(), "note": h.note }),
                Some(_) => row["help_waits"] = json!(true),
                None => {}
            }
            row
        })
        .collect())
}

/// What a missing secret's row says of where to get it, for a prompt: the page by its `key`
/// (`url`, or `host` where an address may be shown changed), then the note.
fn help_lines(row: &serde_json::Value, key: &str, get: &str) -> String {
    let help = &row["help"];
    let page = help[key].as_str().map(|p| format!("{get}{p}\n"));
    page.into_iter().chain(help["note"].as_str().map(|n| format!("{n}\n"))).collect()
}

fn channel_uses(id: &cpt::CompartmentId, cwd: &Path) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut uses = std::collections::BTreeMap::<String, Vec<String>>::new();
    if let Some(c) = find_root(cwd).and_then(|root| cpt::intake::compartments(&root).ok()).and_then(|cs| cs.into_iter().find(|c| c.id == *id)) {
        for (name, ch) in &c.label.channel {
            if let Some(token) = &ch.token {
                uses.entry(token.clone()).or_default().push(format!("channel {name}"));
            }
        }
    }
    uses
}

/// Store one secret for the compartment once the decision stands: the secret-set decision is
/// asked first (a person at a terminal, or a rule for a program) and `value` runs only after it
/// stands, so a refused store never even asks for the value. The value itself is never shown nor
/// logged — only that the secret was set, and by whom.
fn set_checked(
    store: &cpt::secrets::Store,
    cwd: &Path,
    env_session: Option<&str>,
    id: &cpt::CompartmentId,
    name: &str,
    value: impl FnOnce() -> Result<String, CptError>,
) -> Result<(), CptError> {
    cpt::secrets::valid_name(name)?;
    let subject = format!("{id}/{name}");
    let a = cpt::autonomy::Ask { decision: "secret-set", compartment: id.as_str(), subject: &subject, what: name, ..Default::default() };
    let (by, _) = person_or_rule("cpt secret set", &a, env_session, &root_of(None, cwd).unwrap_or_else(|_| cwd.to_path_buf()), None)?;
    let value = value()?;
    cpt::secrets::valid_value(&value)?;
    store.set(id, name, value.trim_end_matches(['\r', '\n']))?;
    if let Some(root) = find_root(cwd) {
        audit::append(
            &root,
            &json!({ "tool": "cpt secret", "access": "secret", "event": "secret", "action": "set", "compartment": id,
                     "name": name, "store": store.backend().describe(), "by": by }),
        )?;
    }
    cpt::diag::CPT.compartment(id.as_str()).note("secret.set", format!("stored {name} for '{id}' in {}", store.backend().describe()));
    Ok(())
}

/// `cpt secret setup <compartment> --window`: each missing secret typed into the OS's own
/// window, which cpt itself starts and reads. For the person only (at a terminal, or through
/// the console they granted): a program with a secret-set rule gives its values on stdin.
fn setup_in_window(
    store: &cpt::secrets::Store,
    config: &Path,
    cwd: &Path,
    env_session: Option<&str>,
    id: &cpt::CompartmentId,
    ja: bool,
) -> Result<(), CptError> {
    use cpt_adapter::driver::prompts::PromptText;
    let ours = || match person(env_session) {
        true => Ok(()),
        false => Err(CptError::people_only(
            "cpt secret setup --window is for the person: at a terminal, or through a console they granted (cpt console grant). \
             A program with a secret-set rule gives name=value lines on stdin, without --window",
        )),
    };
    ours()?;
    let missing = secrets_missing(config, id, cwd)?;
    let mut stored: Vec<String> = Vec::new();
    let mut cancelled = false;
    let walk = |stored: &mut Vec<String>, cancelled: &mut bool| -> Result<(), CptError> {
        if missing.is_empty() {
            return Ok(());
        }
        let window = cpt::secret_window::open(&state_folder()?)?;
        for (n, row) in missing.iter().enumerate() {
            let name = row["name"].as_str().ok_or("a missing secret row without a name")?;
            let used_by: Vec<&str> = row["used_by"].as_array().map(|u| u.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            let (at, of, used_by) = (n + 1, missing.len(), used_by.join(", "));
            let title = format!("cpt: {id} / {name}");
            let (body, ok, cancel) = if ja {
                (
                    format!("{at}/{of}  区画「{id}」の秘密「{name}」を入力してください。\n使う接続: {used_by}\n{}空のまま進むと飛ばします。値はこの機械に保存し、AI には渡しません。", help_lines(row, "host", "取得先: ")),
                    "登録",
                    "中止",
                )
            } else {
                (
                    format!("{at}/{of}  Type the secret {name} of compartment {id}.\nUsed by: {used_by}\n{}Leave it empty to skip. It is stored on this machine and given to no AI.", help_lines(row, "host", "Get it at: ")),
                    "Store",
                    "Cancel",
                )
            };
            let Some(value) = window.ask(&PromptText { title: &title, body: &body, ok, cancel })? else {
                *cancelled = true;
                return Ok(());
            };
            if value.is_empty() {
                continue;
            }
            // The window may have been open for minutes: the grant may be gone by now.
            ours()?;
            set_checked(store, cwd, env_session, id, name, || Ok(value))?;
            stored.push(name.to_owned());
        }
        Ok(())
    };
    // What was stored before a failure stays stored: the error says so.
    walk(&mut stored, &mut cancelled).map_err(|e| {
        e.context(|m| match stored.as_slice() {
            [] => format!("{m}; nothing was stored. At a terminal: cpt secret setup {id}"),
            s => format!("{m}; already stored: {}. For the rest, at a terminal: cpt secret setup {id}", s.join(", ")),
        })
    })?;
    let left: Vec<&str> = missing.iter().filter_map(|r| r["name"].as_str()).filter(|n| !stored.iter().any(|s| s == n)).collect();
    print_json("cpt.secret-setup/1", &json!({ "compartment": id, "stored": stored, "missing": left, "cancelled": cancelled }));
    Ok(())
}

// Only direct set takes an arbitrary name. Setup already knows its users.
fn warn_unused(config: &Path, cwd: &Path, id: &cpt::CompartmentId, name: &str) -> Result<(), CptError> {
    if channel_uses(id, cwd).contains_key(name) {
        return Ok(());
    }
    // A name nothing uses is often a typo: say so (it is stored all the same).
    match secret_uses(config).get(name) {
        None => cpt::diag::CPT.compartment(id.as_str()).note(
            "secret.unused",
            format!(
                "note: no definition in {} uses '{name}' yet ({{secret:{name}}} in a connector, or key_secret = \"{name}\")",
                config.join(cpt::connect::CONNECTIONS_FILE).display()
            ),
        ),
        Some(users) => {
            let allow = label_allow(id, cwd)?;
            if !users.iter().any(|u| allow.iter().any(|a| cpt::label::covers(a, u))) {
                cpt::diag::CPT
                    .compartment(id.as_str())
                    .note("secret.unused", format!("note: '{name}' is used by {}, which '{id}''s label does not allow", users.join(", ")));
            }
        }
    }
    Ok(())
}

/// `cpt secret`: each compartment's secrets, in the OS's credential store.
pub(crate) fn secret_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    let config = config_folder()?;
    let store = cpt::secrets::Store::host(&config)?;
    let compartment = |name: &str| -> Result<cpt::CompartmentId, CptError> {
        let id = cpt::CompartmentId::new(name)?;
        known_compartment(id.as_str(), cwd)?;
        // From inside a session, only its own compartment's names.
        if let Some(own) = env_session.filter(|s| *s != id.as_str()) {
            return Err(format!("a session of '{own}' sees only its own compartment's secrets").into());
        }
        Ok(id)
    };
    let record = |action: &str, id: &cpt::CompartmentId, name: &str, by: &str| -> Result<(), String> {
        if let Some(root) = find_root(cwd) {
            audit::append(
                &root,
                &json!({ "tool": "cpt secret", "access": "secret", "event": "secret", "action": action, "compartment": id,
                                          "name": name, "store": store.backend().describe(), "by": by }),
            )?;
        }
        Ok(())
    };
    match rest {
        [] | ["list"] | ["list", _] => {
            let ids: Vec<cpt::CompartmentId> = match (rest.get(1), env_session) {
                (Some(c), _) => vec![compartment(c)?],
                (None, Some(own)) => vec![cpt::CompartmentId::new(own)?],
                (None, None) => {
                    let root = root_of(None, cwd)?;
                    cpt::run::compartments(&root)?.into_iter().map(|(c, _)| c).filter(|c| !c.is_common()).collect()
                }
            };
            let mut items = Vec::new();
            let mut needed = Vec::new();
            let uses = secret_uses(&config);
            for id in ids {
                let channels = channel_uses(&id, cwd);
                for i in store.list(&id)? {
                    let mut users = uses.get(&i.name).cloned().unwrap_or_default();
                    users.extend(channels.get(&i.name).into_iter().flatten().cloned());
                    items.push(json!({ "compartment": id, "name": i.name, "store": i.backend.describe(), "service": cpt::secrets::service(&config, &id), "added": i.added,
                                       "used_by": users }));
                }
                needed.extend(secrets_missing(&config, &id, cwd)?);
            }
            print_json("cpt.secrets/1", &json!({ "store": store.backend().describe(), "items": items, "missing": needed }));
        }
        ["set", c, name] => {
            let id = compartment(c)?;
            cpt::secrets::valid_name(name)?;
            // The person types it unseen; a program outside sessions, by a secret-set rule,
            // gives it on stdin (read and checked before the rule is asked). Never shown,
            // never in the log (only that it was set, and by whom).
            let given = if person(env_session) || env_session.is_some() || under_a_session() {
                None
            } else {
                use std::io::Read;
                let mut v = String::new();
                std::io::stdin()
                    .take(cpt::secrets::VALUE_MAX as u64 + 3)
                    .read_to_string(&mut v)
                    .map_err(|e| format!("cpt secret set reads the value on stdin: {e}"))?;
                let v = v.trim_end_matches(['\r', '\n']).to_owned();
                cpt::secrets::valid_value(&v)?;
                Some(v)
            };
            set_checked(&store, cwd, env_session, &id, name, || match given {
                Some(v) => Ok(v),
                None => rpassword::prompt_password(format!("value of {name} for '{id}' (not shown): ")).map_err(|e| e.to_string().into()),
            })?;
            warn_unused(&config, cwd, &id, name)?;
        }
        ["setup", c, "--window", options @ ..] => {
            let ja = match options {
                [] | ["--lang", "en"] => false,
                ["--lang", "ja"] => true,
                _ => return Err(usage_of(&[["secret"].as_slice(), rest].concat())),
            };
            setup_in_window(&store, &config, cwd, env_session, &compartment(c)?, ja)?;
        }
        ["setup", c] => {
            let id = compartment(c)?;
            // Walk through what the compartment's allowed connections and channels still need,
            // one secret at a time. At a terminal each value is typed unseen (an empty answer
            // skips that secret); piped, stdin carries them as `name=value` lines — never in
            // argv, never in a file. Each store is its own secret-set decision.
            let missing = secrets_missing(&config, &id, cwd)?;
            if missing.is_empty() {
                cpt::diag::CPT
                    .compartment(id.as_str())
                    .note("secret.setup", format!("'{id}' already has every secret its allowed connections and channels need"));
                return Ok(ExitCode::SUCCESS);
            }
            use std::io::IsTerminal;
            let interactive = std::io::stdin().is_terminal();
            let piped: std::collections::BTreeMap<String, String> = if interactive {
                Default::default()
            } else {
                // The most the answer can legitimately be: each missing secret's value, its
                // name and the '=' and newline around it. More on stdin is too large an
                // answer, never a shorter value quietly stored.
                let cap = (cpt::secrets::VALUE_MAX + 8 + 64) as u64 * missing.len() as u64;
                let text = cpt_client::files::read_string_at_most(std::io::stdin(), cap)
                    .map_err(|e| format!("cpt secret setup reads the values on stdin, at most the missing secrets' worth: {e}"))?;
                let mut map = std::collections::BTreeMap::new();
                for (index, line) in text.lines().enumerate() {
                    if line.is_empty() {
                        continue;
                    }
                    let invalid = || CptError::usage(format!("cpt secret setup: line {} needs name=value with a valid secret name", index + 1));
                    let (name, value) = line.split_once('=').ok_or_else(invalid)?;
                    // The entire line may be a misplaced credential, including the prefix.
                    cpt::secrets::valid_name(name).map_err(|_| invalid())?;
                    if map.insert(name.to_owned(), value.to_owned()).is_some() {
                        return Err(CptError::usage(format!("cpt secret setup: duplicate name on line {}", index + 1)));
                    }
                }
                map
            };
            let mut stored = Vec::new();
            let mut skipped = Vec::new();
            for row in &missing {
                let name = row["name"].as_str().ok_or("a missing secret row without a name")?;
                let used_by: Vec<&str> = row["used_by"].as_array().map(|u| u.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
                let value = if interactive {
                    let v = rpassword::prompt_password(format!(
                        "{}value of {name} for '{id}' (used by {}; empty to skip): ",
                        help_lines(row, "url", "get it at: "),
                        used_by.join(", ")
                    ))
                    .map_err(|e| e.to_string())?;
                    if v.trim_end_matches(['\r', '\n']).is_empty() {
                        None
                    } else {
                        Some(v)
                    }
                } else {
                    piped.get(name).filter(|v| !v.is_empty()).cloned()
                };
                let Some(value) = value else {
                    skipped.push(name.to_owned());
                    continue;
                };
                set_checked(&store, cwd, env_session, &id, name, || Ok(value))?;
                stored.push(name.to_owned());
            }
            if skipped.is_empty() {
                cpt::diag::CPT.compartment(id.as_str()).note("secret.setup", format!("'{id}' now has every secret it needs ({} stored)", stored.len()));
            } else {
                cpt::diag::CPT.compartment(id.as_str()).note("secret.setup", format!("stored {}; still missing: {}", stored.join(", "), skipped.join(", ")));
            }
        }
        ["remove", c, name] => {
            let id = compartment(c)?;
            let subject = format!("{id}/{name}");
            let a = cpt::autonomy::Ask { decision: "secret-remove", compartment: id.as_str(), subject: &subject, what: "remove", ..Default::default() };
            let (by, _) = person_or_rule("cpt secret remove", &a, env_session, &root_of(None, cwd).unwrap_or_else(|_| cwd.to_path_buf()), None)?;
            if !store.remove(&id, name)? {
                return Err(format!("compartment '{id}' has no secret '{name}'").into());
            }
            record("remove", &id, name, &by)?;
            cpt::diag::CPT.compartment(id.as_str()).note("secret.remove", format!("removed {name} of '{id}'"));
        }
        _ => return Err(usage_of(&[["secret"].as_slice(), rest].concat())),
    }
    Ok(ExitCode::SUCCESS)
}

/// `cpt __mcp-bridge <compartment>`: a connector of the compartment's session, behind cpt's bridge.
/// A remote one's URL and headers (`CPT_MCP_URL`, `CPT_MCP_HEADERS`) are filled with its
/// secrets here, in memory; a command one (`CPT_MCP_COMMAND`, `CPT_MCP_ARGS`, `CPT_MCP_ENV`)
/// is started as the bridge's child, its `{secret:}` values filled in its environment.
/// Either way the bridge checks every `tools/call` against the launch's gate policies
/// (`CPT_RUN`, `CPT_ROOT` name the launch) before it reaches the connector.
/// Only for a caller cpt started, which it shows before any secret is read
/// ([`cpt::mcp_bridge::Caller::shown`]): the launch's key, or the key of cpt's own call.
/// The variables alone show nothing; where the session's box does not close the OS's
/// store to cpt, they would let the agent's shell have any compartment's secrets filled in.
/// `own_call` (`--own-call`): cpt itself calls, for a write it makes; a remote connector's
/// bridge then ends as soon as no answer can come (see `mcp_bridge::run`).
pub(crate) fn mcp_bridge(compartment: &str, own_call: bool) -> Result<ExitCode, CptError> {
    let id = cpt::CompartmentId::new(compartment)?;
    let env = |k: &str| std::env::var(k).ok();
    let name = std::env::var("CPT_MCP_NAME").unwrap_or_else(|_| id.as_str().to_owned());
    cpt::name::check("connector name", &name)?;
    // Before the store is opened: who started this bridge.
    let caller = cpt::mcp_bridge::Caller::shown(id.as_str(), &name, &env).map_err(CptError::refused)?;
    let store = cpt::secrets::Store::host(&config_folder()?)?;
    let policy = std::sync::Arc::new(cpt::mcp_bridge::Policy::load(&name, &caller, &env));
    if let Ok(command) = std::env::var("CPT_MCP_COMMAND") {
        let mut args: Vec<String> =
            serde_json::from_str(&std::env::var("CPT_MCP_ARGS").unwrap_or_else(|_| "[]".into())).map_err(|e| format!("CPT_MCP_ARGS: {e}"))?;
        // A connector with hosts reaches them through cpt's door only: the door is opened
        // here, its passages recorded under the launch, and it closes with the bridge.
        let root = env("CPT_ROOT").filter(|r| !r.is_empty()).map(PathBuf::from);
        let mut door = None;
        if let Some(h) = env("CPT_MCP_HOSTS") {
            let hosts: Vec<String> = serde_json::from_str(&h).map_err(|e| format!("CPT_MCP_HOSTS: {e}"))?;
            let root = root.as_deref().ok_or("a connector with hosts runs in a managed tree, where its passages are recorded")?;
            let exe = std::env::current_exe().map_err(|e| format!("cannot find cpt itself: {e}"))?;
            let run = match &caller {
                cpt::mcp_bridge::Caller::Launch { run, .. } => run.clone(),
                cpt::mcp_bridge::Caller::Cpt => format!("connector:{name}"),
            };
            door = Some(cpt::egress::Door::open_with(&exe, &hosts, root, &run, id.as_str())?);
        }
        let proxy = door.as_ref().map(|d| format!("http://127.0.0.1:{}", d.port));
        let uses = |p: &str| args.iter().any(|a| a.contains(p)) || std::env::var("CPT_MCP_ENV").is_ok_and(|e| e.contains(p));
        let compartment_dir = if uses("{work}") || uses("{compartment}") {
            let root = root.as_deref().ok_or("{compartment} and {work} are the compartment's folders: the connector runs in a managed tree")?;
            Some(
                cpt::run::compartments(root)?
                    .into_iter()
                    .find(|(c, _)| c == &id)
                    .map(|(_, d)| d)
                    .ok_or_else(|| CptError::not_found(format!("no compartment '{id}' in the tree")))?,
            )
        } else {
            None
        };
        let work = if uses("{work}") {
            let dir = compartment_dir.as_ref().expect("compartment_dir is present when {work} is used");
            let work_root = dir.join("work");
            if std::fs::symlink_metadata(&work_root).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(CptError::refused(format!("{} is a link", work_root.display())));
            }
            let w = work_root.join(&name);
            if std::fs::symlink_metadata(&w).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(CptError::refused(format!("{} is a link", w.display())));
            }
            std::fs::create_dir_all(&w).map_err(|e| format!("cannot create {}: {e}", w.display()))?;
            Some(w.to_string_lossy().into_owned())
        } else {
            None
        };
        let place = |s: &str| -> String {
            let mut s = s.to_owned();
            if let Some(p) = &proxy {
                s = s.replace("{proxy}", p);
            }
            if let Some(w) = &work {
                s = s.replace("{work}", w);
            }
            if let Some(d) = &compartment_dir {
                s = s.replace("{compartment}", &d.to_string_lossy());
            }
            s
        };
        for a in args.iter_mut() {
            *a = place(a);
        }
        let raw: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&std::env::var("CPT_MCP_ENV").unwrap_or_else(|_| "{}".into())).map_err(|e| format!("CPT_MCP_ENV: {e}"))?;
        let mut env_pairs = Vec::new();
        let mut values = Vec::new();
        for (k, v) in raw {
            let v = v.as_str().ok_or_else(|| format!("env {k}: not text"))?;
            for name in cpt::secrets::references(v) {
                values.push(store.get(&id, &name)?);
            }
            env_pairs.push((k.clone(), place(&cpt::secrets::fill(&store, &id, v).map_err(|e| format!("env {k}: {e}"))?)));
        }
        if let Some(d) = &door {
            env_pairs.extend(d.env().into_iter().map(|(k, v)| (k, v.to_string_lossy().into_owned())));
        }
        cpt::mcp_bridge::run_stdio(&command, &args, &env_pairs, &values, policy)?;
        drop(door);
        return Ok(ExitCode::SUCCESS);
    }
    let url = cpt::secrets::fill(&store, &id, &std::env::var("CPT_MCP_URL").map_err(|_| "CPT_MCP_URL is not set")?)?;
    let transport = cpt::mcp_bridge::Transport::parse(&std::env::var("CPT_MCP_TYPE").unwrap_or_default())?;
    let raw: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&std::env::var("CPT_MCP_HEADERS").unwrap_or_else(|_| "{}".into())).map_err(|e| format!("CPT_MCP_HEADERS: {e}"))?;
    let mut headers = Vec::new();
    let mut values = Vec::new();
    for name in cpt::secrets::references(&std::env::var("CPT_MCP_URL").unwrap_or_default()) {
        values.push(store.get(&id, &name)?);
    }
    for (k, v) in raw {
        let v = v.as_str().ok_or_else(|| format!("header {k}: not text"))?;
        for name in cpt::secrets::references(v) {
            values.push(store.get(&id, &name)?);
        }
        headers.push((k.clone(), cpt::secrets::fill(&store, &id, v).map_err(|e| format!("header {k}: {e}"))?));
    }
    cpt::mcp_bridge::run(&url, transport, &headers, &values, policy, own_call)?;
    Ok(ExitCode::SUCCESS)
}

/// `cpt __with-secrets <compartment> -- <program>`: how cpt once started a command
/// connector with its secrets. Refused now. cpt starts every connector behind its bridge,
/// which shows who started it; this entry took the caller's word (`CPT_SESSION`) and
/// filled secrets into any program, and what could still show a launch's key here is the
/// launch's own agent, which gets no secret.
pub(crate) fn with_secrets(compartment: &str) -> Result<ExitCode, CptError> {
    let id = cpt::CompartmentId::new(compartment)?;
    Err(CptError::refused(format!(
        "cpt __with-secrets no longer starts anything: cpt starts each connector of a session behind its bridge and fills its secrets there. \
         Put the connector in connections.toml (env = {{ NAME = \"{{secret:<name>}}\" }}), allow it in the label of '{id}', and start the session with cpt run"
    )))
}

/// `cpt tools`: the managed tool runtimes of this machine.
pub(crate) fn tools_cmd(rest: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    let state = state_folder()?;
    let reg = cpt::runtime::Registry::load(config_dir().as_deref(), &state)?;
    let ids = |names: &[&str]| -> Result<Vec<&cpt::runtime::Record>, String> {
        if names.is_empty() {
            return Err("name a tool: cpt tools lists them".into());
        }
        names.iter().map(|n| reg.get(n)).collect()
    };
    // Installing, pinning and removing change what reads every compartment's data: a person's
    // act, recorded with the machine's tools and in this tree's audit log.
    let record = |event: &str, r: &cpt::runtime::Record, detail: serde_json::Value| -> Result<(), String> {
        let line = json!({ "time": cpt::clock::now_unix(), "event": event, "tool_id": r.tool_id, "by": caller(), "detail": detail });
        let journal = reg.root.join("journal.jsonl");
        std::fs::create_dir_all(&reg.root).map_err(|e| format!("{}: {e}", reg.root.display()))?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&journal).map_err(|e| e.to_string())?;
        writeln!(f, "{line}").map_err(|e| e.to_string())?;
        if let Some(root) = find_root(cwd) {
            audit::append(
                &root,
                &json!({ "tool": "cpt tools", "access": "tools", "event": event, "tool_id": r.tool_id,
                                          "by": caller(), "detail": detail }),
            )?;
        }
        Ok(())
    };
    match rest {
        [] | ["list"] => {
            let rows: Vec<_> = reg.records.values().map(|r| reg.status(r)).collect();
            print_json("cpt.tools/1", &json!({ "platform": reg.facts.os.name(), "arch": reg.arch, "root": reg.root, "items": rows }));
        }
        ["check", names @ ..] => {
            let rows: Vec<_> = ids(names)?
                .into_iter()
                .map(|r| match reg.check(r) {
                    Ok(v) => json!({ "tool_id": r.tool_id, "ok": true, "output": v, "status": reg.status(r) }),
                    Err(e) => json!({ "tool_id": r.tool_id, "ok": false, "error": e, "status": reg.status(r) }),
                })
                .collect();
            let all_ok = rows.iter().all(|r| r["ok"] == true);
            print_json("cpt.tools-check/1", &json!(rows));
            return Ok(if all_ok { ExitCode::SUCCESS } else { ExitCode::from(1) });
        }
        ["plan", names @ ..] => {
            let rows: Vec<_> = ids(names)?
                .into_iter()
                .map(|r| match reg.plan(r) {
                    Ok(p) => json!({ "tool_id": r.tool_id, "plan": p }),
                    Err(e) => json!({ "tool_id": r.tool_id, "error": e }),
                })
                .collect();
            print_json("cpt.tools-plan/1", &json!(rows));
        }
        [verb @ ("install" | "pin" | "remove"), names @ ..] => {
            let mut rows = Vec::new();
            for r in ids(names)? {
                // A rule installs only what a hash pins and no administrator runs.
                let pinned = r.managed_binary.as_ref().is_some_and(|mb| mb.archive.as_deref() != Some("pkg"))
                    && r.before_install.is_empty()
                    && r.after_install.is_empty();
                let a =
                    cpt::autonomy::Ask { decision: "tools", compartment: "*", subject: &r.tool_id, what: verb, tool: Some(&r.tool_id), ..Default::default() };
                let what = format!("cpt tools {verb} {}", r.tool_id);
                let (_, by_rule) = person_or_rule(&what, &a, env_session, &root_of(None, cwd).unwrap_or_else(|_| cwd.to_path_buf()), None)?;
                if by_rule && *verb == "install" && !pinned {
                    return Err(CptError::people_only(format!(
                        "{what} is for a person at a terminal: its install is not a hash-pinned download (or needs the administrator)"
                    )));
                }
                let row = match *verb {
                    "install" => {
                        cpt::diag::note("tools.install", format!("installing {} ({})", r.tool_id, r.display_name));
                        let st = reg.install(r)?;
                        record("install", r, json!(st))?;
                        json!(st)
                    }
                    "pin" => {
                        let st = reg.pin(r)?;
                        record("pin", r, json!(st))?;
                        json!(st)
                    }
                    _ => {
                        let removed = reg.remove(r)?;
                        record("remove", r, json!({ "removed": removed }))?;
                        json!({ "tool_id": r.tool_id, "removed": removed })
                    }
                };
                rows.push(row);
            }
            print_json(&format!("cpt.tools-{verb}/1"), &json!(rows));
        }
        _ => return Err(usage_of(&[["tools"].as_slice(), rest].concat())),
    }
    Ok(ExitCode::SUCCESS)
}
