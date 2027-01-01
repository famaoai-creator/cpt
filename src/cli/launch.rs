//! `cpt run`, `cpt ask`, `cpt hook`, `cpt context`, `cpt sessions` and `cpt tell`: starting agents and what they see.

use crate::*;

/// How long the look at a compartment's files may take before a launch says what it waits for.
const SLOW_LOOK: std::time::Duration = std::time::Duration::from_secs(2);

/// What `work` gives; `say` runs once, beside it, if it takes longer than `after`.
fn saying_if_slow<T>(after: std::time::Duration, say: impl FnOnce() + Send, work: impl FnOnce() -> T) -> T {
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|s| {
        s.spawn(move || {
            if waiting.recv_timeout(after) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                say();
            }
        });
        // Dropped when the work ends, however it ends: the thread stops waiting.
        let _done = done;
        work()
    })
}

/// `cpt run ...`.
pub(crate) fn run_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["run", rest @ ..] => {
            if env_session.is_some() {
                return Err(CptError::people_only("cpt run starts an agent; a session (CPT_SESSION is set) does not start others"));
            }
            let (mut print_only, mut llm, mut rest, mut from_ask, mut model, mut effort, mut peer_of, mut role) =
                (false, None, rest, false, None, None, None, None);
            let (mut ext_ref, mut carries): (Option<&str>, Vec<String>) = (None, Vec::new());
            let mut delegated_by: Option<&str> = None;
            let mut ask_task_sha256: Option<&str> = None;
            let mut required_gate = None;
            loop {
                match rest {
                    ["--print", tail @ ..] => (print_only, rest) = (true, tail),
                    // Internal: `cpt ask` is the client (see below).
                    ["--client-cpt-ask", tail @ ..] => (from_ask, rest) = (true, tail),
                    ["--require-gate-sha256", hash, tail @ ..] if from_ask && cpt_client::is_sha256(hash) => (required_gate, rest) = (Some(*hash), tail),
                    ["--ask-task-sha256", hash, tail @ ..] if from_ask && cpt_client::is_sha256(hash) => (ask_task_sha256, rest) = (Some(*hash), tail),
                    // Internal: a session's cpt server starts this one to talk with (see cpt::mail).
                    ["--talk-peer-of", r, tail @ ..] if cpt::mail::valid_run(r) => (peer_of, rest) = (Some(*r), tail),
                    // Internal: a directing session's cpt server starts a member of its team.
                    ["--delegated-by", r, tail @ ..] if cpt::mail::valid_run(r) => (delegated_by, rest) = (Some(*r), tail),
                    ["--llm", name, tail @ ..] => (llm, rest) = (Some(*name), tail),
                    ["--model", m, tail @ ..] => (model, rest) = (Some(*m), tail),
                    ["--effort", e, tail @ ..] => (effort, rest) = (Some(*e), tail),
                    ["--role", r, tail @ ..] => (role, rest) = (Some(*r), tail),
                    ["--ref", r, tail @ ..] => (ext_ref, rest) = (Some(*r), tail),
                    ["--carries", c, tail @ ..] => (carries, rest) = ([carries, vec![c.to_string()]].concat(), tail),
                    _ => break,
                }
            }
            if let Some(r) = ext_ref {
                if !valid_ref(r) {
                    return Err(format!("--ref {r:?}: letters, digits and . _ : / - (at most 128)").into());
                }
            }
            let extra: Vec<&str> = match rest {
                ["--", tail @ ..] => tail.to_vec(),
                [] => Vec::new(),
                _ => return Err(CptError::usage("usage: cpt run [--print] [--llm <name>] [--role <role>] [--model <model>] [--effort <effort>] [--ref <id>] [--carries <owner>:<agreement>]... [-- <agent args>...]")),
            };
            let exe = std::env::current_exe().map_err(|e| format!("cannot find the cpt binary: {e}"))?;
            let home = cpt_client::env::home().ok_or("HOME is not set")?;
            let today = match find_root(&cwd) {
                Some(r) => cpt::clock::today(&r)?,
                None => cpt::clock::date(cpt::clock::now_unix()),
            };
            let config = config_folder()?;
            let connections = cpt::connect::Connections::load(&config)?;
            let agents = state_folder()?.join("agents");
            let run_id = format!("run-{}-{}", cpt::clock::now_unix(), std::process::id());
            // cpt's own settings, and the variables the built-in engine drivers read.
            let mut pass_env: Vec<(String, String)> = ["CPT_STATE_DIR", "CPT_CONFIG_DIR", "CPT_SECRET_BACKEND", "CPT_FILE_SECRETS"]
                .iter()
                .map(|k| k.to_string())
                .chain(cpt_perception::builtin_driver::env_vars())
                .chain(cpt_perception::engines::OCR_SETTINGS.map(String::from))
                .filter_map(|k| std::env::var(&k).ok().map(|v| (k, v)))
                .collect();
            // The launch's key: the agent and what it starts show it to be taken for this
            // launch; the record keeps its SHA-256.
            let run_key = cpt::life::new_key()?;
            pass_env.push((cpt::life::KEY_ENV.to_owned(), run_key.clone()));
            if let Some(d) = delegated_by {
                // Only a running directing session with a live grant, in this compartment,
                // for a role of its team.
                let root = find_root(&cwd).ok_or("not inside a managed tree")?;
                let state = state_folder()?;
                let Some((_, g)) = cpt::orchestrate::grant_of_run(&root, &state, d, cpt::clock::now_unix()) else {
                    return Err(format!("--delegated-by {d}: no directing session with a live grant").into());
                };
                let here = locate(&cwd, &cwd)?.location.compartment().cloned();
                if !from_ask || here.as_ref() != Some(&g.compartment) || !role.is_some_and(|r: &str| g.team.iter().any(|t| t == r)) {
                    return Err("--delegated-by is cpt's own: a member of the team, in its compartment".into());
                }
            }
            if let Some(p) = peer_of {
                if !from_ask {
                    return Err("--talk-peer-of is cpt's own".into());
                }
                pass_env.push((cpt::mail::PEER_OF_ENV.to_owned(), p.to_owned()));
            }
            // What a rule gave the label for a time and is over goes before the label is read.
            if let Some((root, c)) = locate(&cwd, &cwd).ok().and_then(|l| Some((l.location.root()?.to_path_buf(), l.location.compartment()?.clone()))) {
                cpt::frame::lent::settle(&root, &state_folder()?, c.as_str(), cpt::clock::now_unix())
                    .map_err(|e| format!("what a rule gave {c}'s label for a time is over and could not be taken back, so nothing starts: {}", e.message))?;
            }
            let plan = cpt::run::plan(&cpt::run::Input {
                role,
                cwd: &cwd,
                cpt_exe: &exe,
                home: &home,
                today: &today,
                run_id: &run_id,
                connections: &connections,
                llm,
                model,
                effort,
                pass_env: &pass_env,
                agents: &agents,
                config_dir: &config,
            })?;
            let described = plan.adapter.describe();
            let refusals = &described.refusals;
            if let Some(bad) = refused_arg(refusals, &extra, from_ask) {
                return Err(format!("{}'s '{bad}' is not run as a compartment: {}", plan.agent_display, refusals.why).into());
            }
            if print_only {
                let files: Vec<_> = plan.files.iter().map(|(p, text)| json!({ "path": p, "text": text })).collect();
                let skills: Vec<_> = plan.skills.iter().map(|s| json!({ "name": s.name, "from": s.from, "path": s.src, "sha256": s.sha256 })).collect();
                let retained = plan.adapter.generated_skill_dir().map(|_| cpt::skills::retained(&plan.agent_home));
                // Some adapters configure MCP internally and return no server map.
                let session_knowledge_read = !plan.scoped_read_only && plan.mcp["mcpServers"].as_object().is_none_or(|servers| servers.contains_key("cpt"));
                print_json(
                    "cpt.run-plan/1",
                    &json!({ "connection_profile_sha256": plan.connection_profile_sha256,
                                    "retained_skills": retained, "session_knowledge_read": session_knowledge_read, "agent": plan.agent, "llm": plan.llm, "model": plan.model, "effort": plan.effort,
                                    "notes": plan.notes, "settings": plan.settings, "mcp": plan.mcp,
                                    "env": plan.env, "args": plan.args, "files": files, "skills": skills }),
                );
                return Ok(ExitCode::SUCCESS);
            }
            // The program, resolved once: what is probed is what starts.
            let program = cpt::adapter::program_to_run(&*plan.adapter, Some(&exe))?;
            // The adapter says whether this binary is the agent it knows how to hold.
            if !described.probe.is_empty() {
                let args: Vec<&str> = described.probe.iter().map(String::as_str).collect();
                if let Some(line) = cpt::detect::program_line(&program, &args) {
                    plan.adapter.program_version(&line)?;
                }
            }
            cpt::platform::create_private_dir(&plan.agent_home).map_err(|e| format!("cannot create {}: {e}", plan.agent_home.display()))?;
            // The settings cpt wrote in the agent's folder at its last launch: changed since?
            // (Only cpt's own: the agent rewrites some of the others itself.)
            let own: Vec<PathBuf> = plan.files.iter().map(|(f, _)| f.clone()).filter(|f| f.starts_with(&plan.agent_home)).collect();
            let before = cpt::run::fingerprint(&own);
            let last = cpt::index::load(&plan.root)
                .map_err(|e| CptError::audit_log(format!("the audit log cannot be trusted, so nothing starts: {e}")))?
                .launches()?
                .into_iter()
                .rev()
                .find(|(_, e)| e.start["agent_home"] == json!(plan.agent_home) && e.start["protected_sha256"].is_object());
            if let Some((last_run, e)) = last {
                let then: std::collections::BTreeMap<String, String> = serde_json::from_value(e.start["protected_sha256"].clone()).unwrap_or_default();
                let changed: Vec<&String> = then
                    .keys()
                    .chain(before.keys())
                    .filter(|k| then.get(*k) != before.get(*k))
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                if !changed.is_empty() {
                    cpt::diag::CPT.compartment(plan.compartment.as_str()).warn(
                        "run.settings",
                        format!("the agent's settings changed since launch {last_run}: {}", changed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")),
                    );
                    cpt::diag::CPT
                        .compartment(plan.compartment.as_str())
                        .warn("run.settings", "  cpt writes its own again; check the others (the agent itself may have changed them)");
                    audit::append(
                        &plan.root,
                        &json!({ "tool": "cpt run", "access": "note", "compartment": plan.compartment,
                        "note": "the agent's settings changed between launches", "since": last_run, "changed": changed }),
                    )?;
                }
            }
            for (f, text) in &plan.files {
                if let Some(d) = f.parent() {
                    std::fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
                }
                std::fs::write(f, text).map_err(|e| format!("cannot write {}: {e}", f.display()))?;
            }
            for path in cpt::skills::place_for_launch(&plan)? {
                cpt::diag::CPT
                    .compartment(plan.compartment.as_str())
                    .note("run.skills", format!("retained generated skills outside discovery at {}", path.display()));
            }
            if plan.adapter.generated_skill_dir().is_some() {
                let usage = cpt::skills::retained_for_warning(&plan.agent_home);
                if usage.warning() {
                    let qualifier = if usage.incomplete { "at least " } else { "" };
                    cpt::diag::CPT.compartment(plan.compartment.as_str()).warn(
                        "run.skills",
                        format!(
                            "Retained skills occupy {qualifier}{} bytes. Review .cpt-retained-* in {}. No files were deleted.",
                            usage.bytes,
                            plan.agent_home.display()
                        ),
                    );
                }
            }
            let state = state_folder()?;
            // The log checked before a launch: the seals, and the open segment line by line
            // (the hook then reads only what is appended). A full segment is sealed.
            audit::verify_open(&plan.root).map_err(|e| CptError::audit_log(format!("the audit log cannot be trusted, so nothing starts: {e}")))?;
            cpt::index::load(&plan.root).map_err(|e| CptError::audit_log(format!("the audit log cannot be trusted, so nothing starts: {e}")))?;
            if let Some(s) = cpt::index::seal(&plan.root, false)? {
                cpt::diag::note("audit.sealed", format!("the audit log's segment {} was sealed ({} lines)", s.file_name(), s.last - s.first + 1));
            }
            // What ended launches left in the state folder and the mailboxes, after 30 days.
            let _ = cpt::life::tidy(&plan.root, &state, 30);
            for gone in cpt::life::sweep(&plan.root, &plan.compartment, Some(&state))? {
                cpt::diag::warn("run.aborted", format!("session {gone} ended without a record; marked aborted"));
            }
            // exec keeps this process id, so the recorded pid is the agent's.
            // What earlier sessions of this compartment used, before their agent prunes it.
            if let Err(e) = cpt::usage::settle(&plan.root, &config, &state, Some(&plan.compartment)) {
                cpt::diag::warn("usage.unrecorded", format!("what earlier sessions used is not recorded yet: {e}"));
            }
            cpt::budget::check_work(&plan.root, &config, plan.compartment.as_str(), ext_ref, &described)?;
            // The operator's budget for the compartment, this month.
            if let Some(b) = cpt::budget::standing(&plan.root, &config, plan.compartment.as_str(), &today)? {
                // What a model without a price cost is not known: a budget that cannot be
                // checked is not a budget.
                if !b.unpriced.is_empty() {
                    return Err(CptError::budget(format!(
                        "compartment '{}' has a budget but used models without a price this month ({}): add them to the \
                         price list ({}), then start again",
                        plan.compartment,
                        b.unpriced.join(", "),
                        cpt::prices::PRICES_FILE
                    )));
                }
                if b.left <= 0.0 {
                    return Err(CptError::budget(format!(
                        "compartment '{}' has spent its budget for {} ({:.2} of {:.2} {}); nothing starts until next month or a larger budget",
                        plan.compartment,
                        b.month,
                        b.spent,
                        b.monthly,
                        b.currency.as_deref().unwrap_or("")
                    )));
                }
                cpt::diag::CPT
                    .compartment(plan.compartment.as_str())
                    .note("run.budget", format!("budget {}: {:.2} of {:.2} {} spent", b.month, b.spent, b.monthly, b.currency.as_deref().unwrap_or("")));
            }
            let mut more = serde_json::Map::new();
            more.insert("agent".into(), json!(described.name));
            more.insert("connection_profile_sha256".into(), json!(plan.connection_profile_sha256));
            more.insert("agent_home".into(), json!(plan.agent_home));
            if let Some(m) = &plan.model {
                more.insert("model".into(), json!(m));
            }
            if let Some(e) = &plan.effort {
                more.insert("effort".into(), json!(e));
            }
            if let Some(p) = peer_of {
                more.insert("peer_of".into(), json!(p));
            }
            if let Some(d) = delegated_by {
                more.insert("delegated_by".into(), json!(d));
            }
            if plan.scoped_read_only {
                more.insert("scoped_read_only".into(), json!(true));
            }
            if let Some(r) = &plan.role {
                more.insert("role".into(), json!(r));
            }
            if let Some(r) = ext_ref {
                more.insert("ref".into(), json!(r));
            }
            if let Some(hash) = ask_task_sha256 {
                more.insert("task_sha256".into(), json!(hash));
            }
            // It starts no session, so no SessionEnd will come (see life::sweep).
            let account = extra.first().filter(|a| described.account_commands.iter().any(|c| c == *a));
            if let Some(c) = account {
                more.insert("account_command".into(), json!(c));
            }
            // What the person's (or the operator's tool's) words carry in, declared.
            let carried = cpt::mail::declared(&plan.root, &plan.compartment, &carries, &today)?;
            // The operator's gate: asked before the launch, kept in its record for the hook.
            let gate = cpt::gate::load(&config)?;
            if let Some(expected) = required_gate {
                cpt::gate::Gate::require_command(gate.as_ref(), expected)?;
                if ask_task_sha256.is_none() || ext_ref.is_none() {
                    return Err("a required gate needs a referenced single-task launch".into());
                }
                if cpt::autonomy::held(&state, &[format!("compartment:{}", plan.compartment)])?.is_some() {
                    return Err("the compartment is held".into());
                }
            }
            if let Some(g) = &gate {
                if g.at("launch") {
                    let request = json!({
                        "point": "launch", "run": run_id, "compartment": plan.compartment, "llm": plan.llm, "agent": described.name,
                        "model": plan.model, "effort": plan.effort, "role": plan.role, "ref": ext_ref, "peer_of": peer_of,
                        "task_sha256": ask_task_sha256,
                        "retention": plan.contract.retention.map(|r| r.to_string()), "routing": plan.contract.routing,
                    });
                    if let Some(why) = cpt::gate::consult(&plan.root, g, request) {
                        return Err(CptError::gate(why));
                    }
                }
                more.insert("gate".into(), json!(g));
            }
            // What cpt wrote for the agent, so that cpt's own agent can tell its settings
            // from a copy someone else wrote.
            let written: serde_json::Map<String, serde_json::Value> =
                plan.files.iter().map(|(f, text)| (f.display().to_string(), json!(cpt::audit::sha256_hex(text.as_bytes())))).collect();
            more.insert("files_sha256".into(), json!(written));
            more.insert("key_sha256".into(), json!(cpt::life::key_sha256(&run_key)));
            // What each connector's bridge runs: the bridge fills secrets for these only.
            more.insert("connectors_sha256".into(), json!(plan.bridged));
            more.insert("protected".into(), json!(plan.protected));
            if !plan.skills.is_empty() {
                let skills: serde_json::Map<String, serde_json::Value> =
                    plan.skills.iter().map(|s| (s.name.clone(), json!({ "from": s.from, "sha256": s.sha256 }))).collect();
                more.insert("skills".into(), json!(skills));
            }
            // The connector tools that only read: the only ones the session calls itself.
            // And, of a sign-in's connectors, the tools a person keeps deciding: recorded with
            // the launch, so both hold as they were when it started.
            let tools = cpt::connect::Connections::load(&config)?;
            more.insert("reads".into(), json!(tools.reads));
            more.insert("confirm".into(), json!(tools.confirm));
            more.insert("protected_sha256".into(), json!(cpt::run::fingerprint(&own)));
            // What the folder holds now, so that what shell commands write can be tagged: taken
            // before the start is recorded, so whoever sees the start (a talk waiting to begin)
            // knows the folder was looked at before anything the launch could be told.
            // An account command runs no shell, so it does not wait for this; but one given
            // another compartment's information is settled against it (see life::sweep).
            if account.is_none() || !carried.is_empty() {
                let say = || {
                    cpt::diag::CPT.compartment(plan.compartment.as_str()).note(
                        "run.files",
                        format!(
                            "still reading the files in {} before the start, to tell later what the session wrote; with gigabytes there this takes \
                             minutes, at every launch (build output is better kept outside the compartment)",
                            plan.dir.display()
                        ),
                    );
                };
                saying_if_slow(SLOW_LOOK, say, || cpt::diff::baseline(&plan.root, &state, &run_id, &plan.dir))?;
            }
            cpt::life::start_with(&plan.root, &plan.compartment, &run_id, &plan.llm, std::process::id(), more)?;
            if peer_of.is_some() {
                // The peer was started in its starter's group (see cpt::ask): it leaves that
                // group only once its start is in the log, so a close of the starter either
                // stops it with that group or finds it by this record. Never the gap between.
                if let Err(e) = cpt::platform::become_group_leader() {
                    let _ = cpt::life::end(&plan.root, &run_id, "the talk peer could not head its process group");
                    return Err(format!("cannot start the talk peer in its own process group: {e}").into());
                }
            }
            cpt::life::confirm_start(&plan.root, &plan.compartment, &run_id)?;
            cpt::life::record_active_launch(&state, &plan.root, &run_id, std::process::id(), cpt::life::process_started(std::process::id()).as_deref())?;
            cpt::mail::take_in(&plan.root, &plan.compartment, &run_id, &carried, "what the words it was started with carry, as declared (--carries)")?;
            cpt::diag::CPT
                .compartment(plan.compartment.as_str())
                .note("run.start", format!("starting {} as compartment '{}' ({run_id})", plan.agent, plan.compartment));
            for n in &plan.notes {
                cpt::diag::CPT.compartment(plan.compartment.as_str()).note("run.start", format!("  {n}"));
            }
            // `cpt`: cpt's own agent, this very binary.
            let mut cmd = std::process::Command::new(&program);
            cmd.args(&plan.args).args(&extra);
            // The agent gets the contract's environment, not the shell's: no other LLM
            // credentials, and nothing of an agent session this was started from (its
            // messaging socket would be a way out of the compartment).
            let inherited = cpt::run::inherited_prefixes(Some(&config));
            for (k, _) in std::env::vars() {
                if inherited.iter().any(|p| k.starts_with(p.as_str())) {
                    cmd.env_remove(&k);
                }
            }
            cmd.envs(plan.env.iter().map(|(k, v)| (k, v)));
            let err = cpt::platform::exec_with_cleanup(cmd, || cpt::life::clear_active_launch(&state, &run_id)); // only returns on failure
            cpt::life::end(&plan.root, &run_id, "failed to start")?;
            cpt::life::clear_active_launch(&state, &run_id);
            Err(format!("cannot start {}: {err}", program.display()).into())
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt ask ...`.
pub(crate) fn ask_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["ask", rest @ ..] => {
            if env_session.is_some() {
                return Err(CptError::people_only("cpt ask starts an agent; a session (CPT_SESSION is set) does not start others"));
            }
            let (mut llm, mut resume, mut rest, mut model, mut effort, mut role) = (None, None, rest, None, None, None);
            let (mut ext_ref, mut carries, mut required_gate) = (None, Vec::new(), None);
            let mut events = false;
            loop {
                match rest {
                    ["--events", tail @ ..] => (events, rest) = (true, tail),
                    ["--require-gate-sha256", hash, tail @ ..] if cpt_client::is_sha256(hash) => (required_gate, rest) = (Some(*hash), tail),
                    ["--require-gate-sha256", ..] => return Err("expected a lowercase gate SHA-256".into()),
                    ["--ref", r, tail @ ..] => (ext_ref, rest) = (Some(*r), tail),
                    ["--carries", c, tail @ ..] => (carries, rest) = ([carries, vec![c.to_string()]].concat(), tail),
                    ["--llm", name, tail @ ..] => (llm, rest) = (Some(*name), tail),
                    ["--role", r, tail @ ..] => (role, rest) = (Some(*r), tail),
                    ["--model", m, tail @ ..] => (model, rest) = (Some(*m), tail),
                    ["--effort", e, tail @ ..] => (effort, rest) = (Some(*e), tail),
                    ["--resume", id, tail @ ..] => (resume, rest) = (Some(*id), tail),
                    _ => break,
                }
            }
            if rest.is_empty() {
                return Err(CptError::usage("usage: cpt ask [--events] [--llm <name>] [--role <role>] [--model <model>] [--effort <effort>] [--resume <conversation>] [--ref <id>] [--carries <owner>:<agreement>]... <task> [<task>...]"));
            }
            // A signal from here on ends the turn, stops the agent and records the end (exit 130).
            cpt::interrupt::listen();
            let tasks: Vec<String> = rest.iter().map(|s| s.to_string()).collect();
            let (chosen_name, adapter) = cpt::ask::agent_for_request(&cwd, &config_folder()?, llm, role, model, effort)?;
            let exe = cpt::ask::exe()?;
            // While the session works, its questions that an answer rule takes are answered
            // (the session waits for them with ask_answers). Nothing without such a rule.
            let answering = answerer_while(&cwd);
            // --events: what the agent does, a cpt.ask-event/1 line at a time as it happens;
            // the last line is the whole answer (event "done", its "ask" a cpt.ask/1).
            let mut say = |e: cpt::ask::AskEvent| {
                if events {
                    use std::io::Write;
                    let mut out = std::io::stdout().lock();
                    let _ = writeln!(out, "{}", e.json());
                    let _ = out.flush();
                }
            };
            let asked = cpt::ask::ask_streaming(
                &cpt::ask::Request {
                    cpt_exe: &exe,
                    cwd: &cwd,
                    llm: Some(&chosen_name),
                    model,
                    effort,
                    role,
                    ext_ref,
                    carries: &carries,
                    adapter: &*adapter,
                    resume,
                    tasks: &tasks,
                    turn_timeout: std::time::Duration::from_secs(600),
                    state_dir: state_dir().as_deref(),
                    peer_of: None,
                    delegated_by: None,
                    cancel: None,
                },
                required_gate,
                &mut say,
            )?;
            if let Some((stop, join)) = answering {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = join.join();
            }
            let failed = asked.turns.iter().any(|t| t.error.is_some()) || asked.turns.len() < tasks.len();
            let mut report = json!(asked);
            report["schema"] = json!("cpt.ask/1");
            if let Some(r) = ext_ref {
                report["ref"] = json!(r);
            }
            if events {
                println!("{}", json!({ "schema": "cpt.ask-event/1", "event": "done", "ask": report }));
            } else {
                print_json("cpt.ask/1", &report);
            }
            Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS })
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt hook ...`.
pub(crate) fn hook_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["hook", which @ ..] => {
            // Loading and checking all configured module identities is part of
            // the hook deadline. Until the agent format is known, use the same
            // refusal as a load failure.
            const LATE: &str = "cpt's check did not finish in time, so the call is refused; try again";
            let response = std::sync::Arc::new(std::sync::OnceLock::<cpt::adapter::HookOut>::new());
            let late = response.clone();
            std::thread::spawn(move || {
                std::thread::sleep(hook_deadline());
                if !HOOK_ANSWERED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    if let Some(answer) = late.get() {
                        if let Some(s) = &answer.stdout {
                            println!("{s}");
                        }
                        eprintln!("{}", answer.stderr.as_deref().unwrap_or("cpt: the hook's check timed out; refused"));
                        std::process::exit(answer.exit.into());
                    }
                    println!("{}", cpt::adapter::fallback_deny(LATE));
                    eprintln!("{LATE}");
                    std::process::exit(2);
                }
            });
            let Some(found) = hook_adapter(which) else {
                return Err(usage_of(&a));
            };
            let adapter = match found {
                Ok(a) => a,
                Err(e) => {
                    let reason = format!("cannot load the adapter, refusing: {e}");
                    return hook_response(cpt::adapter::HookOut { stdout: Some(cpt::adapter::fallback_deny(&reason)), stderr: Some(reason), exit: 2 });
                }
            };
            let _ = response.set(adapter.render(Some(LATE)));
            let read = cpt_client::files::read_string_at_most(std::io::stdin().lock(), hook::MAX_INPUT_BYTES as u64);
            let out = match read {
                Ok(input) => {
                    let state_dir = state_dir();
                    let run = std::env::var("CPT_RUN").ok();
                    let key = std::env::var(cpt::life::KEY_ENV).ok();
                    let agent_home = std::env::var_os(cpt::run::AGENT_HOME_ENV).map(PathBuf::from);
                    let role = std::env::var(cpt::label::ROLE_ENV).ok().filter(|r| !r.is_empty());
                    let tree_root = std::env::var_os(hook::ROOT_ENV).filter(|r| !r.is_empty()).map(PathBuf::from);
                    let private: Vec<PathBuf> =
                        std::env::var(cpt::run::PRIVATE_ENV).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect();
                    // This process answers one call: the tree is listed once for it.
                    let scan = hook::Scan::default();
                    let env = hook::HookEnv {
                        scan: Some(&scan),
                        limit: Some(hook_deadline()),
                        // Filled in by the hook from its adapter, where they are needed.
                        instructions: &[],
                        session: env_session.as_deref(),
                        state_dir: state_dir.as_deref(),
                        run: run.as_deref(),
                        agent_home: agent_home.as_deref(),
                        private: &private,
                        role: role.as_deref(),
                        // From the launch's record (see cpt::hook).
                        protected: &[],
                        root: tree_root.as_deref(),
                        reads: None,
                        key: key.as_deref(),
                    };
                    // And the index is opened once for as long as the log has nothing new.
                    let _index = cpt::index::keep();
                    hook::run(&*adapter, &input, &env, &std::env::current_dir().unwrap_or_default())
                }
                Err(e) if cpt_client::files::too_large(&e).is_some() => adapter.render(Some(&hook::input_too_large())),
                Err(e) => adapter.render(Some(&format!("cannot read hook input, refusing: {e}"))),
            };
            hook_response(out)
        }
        _ => Err(usage_of(&a)),
    }
}

fn hook_response(out: cpt::adapter::HookOut) -> Result<ExitCode, CptError> {
    if HOOK_ANSWERED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // The deadline passed: its refusal is being given.
        loop {
            std::thread::park();
        }
    }
    if let Some(s) = out.stdout {
        println!("{s}");
    }
    if let Some(s) = out.stderr {
        eprintln!("{s}");
    }
    Ok(ExitCode::from(out.exit))
}

/// `cpt context ...`.
pub(crate) fn context_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["context", rest @ ..] => {
            let (mut run, mut compartment, mut over, mut rest) = (None, None, None, rest);
            loop {
                match rest {
                    ["--compartment", c, tail @ ..] => (compartment, rest) = (Some(cpt::CompartmentId::new(c)?), tail),
                    ["--over", r, tail @ ..] => {
                        let r: f64 = r.parse().ok().filter(|r: &f64| *r > 0.0 && *r <= 1.0).ok_or("--over is a share of the window, e.g. 0.8")?;
                        (over, rest) = (Some(r), tail)
                    }
                    [r, tail @ ..] if run.is_none() && !r.starts_with('-') => (run, rest) = (Some(r.to_string()), tail),
                    [] => break,
                    _ => return Err(usage_of(&["context"])),
                }
            }
            // A session sees its own run only: others' runs are other compartments' business.
            if env_session.is_some() || under_a_session() {
                let own = std::env::var("CPT_RUN").map_err(|_| "cpt context in a session needs its run (CPT_RUN)".to_owned())?;
                if run.as_ref().is_some_and(|r| r != &own) || compartment.is_some() {
                    return Err("a session reads its own run's context only".into());
                }
                run = Some(own);
            }
            let root = cpt::find_root(&cwd).ok_or_else(|| not_managed(&cwd))?;
            let config = config_folder()?;
            let state = state_folder()?;
            let items = cpt::context::snapshots(&root, &config, &state, run.as_deref(), compartment.as_ref())?;
            let mut v = json!({ "items": items });
            if let Some(r) = over {
                v["over"] = json!(items.iter().filter(|s| s.ratio.is_some_and(|x| x >= r)).map(|s| &s.run).collect::<Vec<_>>());
            }
            print_json("cpt.context/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt sessions ...`.
pub(crate) fn sessions_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["sessions", "--ref", reference] => {
            if env_session.is_some() || under_a_session() || !valid_ref(reference) {
                return Err(cpt::CptError::people_only("cpt sessions --ref requires an operator process and a valid reference"));
            }
            let located = locate(&cwd, &cwd)?;
            let Location::Compartment { label, root, .. } = located.location else {
                return Err("run cpt sessions --ref inside the intended compartment".into());
            };
            let items = cpt::index::load(&root)
                .map_err(|e| CptError::audit_log(format!("the audit log cannot be trusted: {e}")))?
                .launches_by_ref(&label.compartment, reference)?;
            print_json(
                "cpt.sessions-ref/1",
                &json!({
                    "compartment": label.compartment, "ref": reference, "items": items,
                }),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["sessions", rest @ ..] => {
            let root = root_of(None, &cwd)?;
            // A running session whose process is gone is recorded as aborted first.
            let state = state_dir();
            for (id, _) in cpt::run::compartments(&root)? {
                cpt::life::sweep(&root, &id, state.as_deref())?;
            }
            let all = cpt::life::runs(&root)?;
            let only = rest.first().map(|n| cpt::CompartmentId::new(n)).transpose()?;
            if let Some(o) = &only {
                known_compartment(o.as_str(), &cwd)?;
            }
            let rows: Vec<_> = all.iter().filter(|r| only.as_ref().is_none_or(|o| &r.compartment == o)).collect();
            print_json("cpt.sessions/1", &serde_json::to_value(rows).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// `cpt tell ...`.
pub(crate) fn tell_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    // As `run` holds them, so the arms read as they did there.
    #[allow(unused_variables)]
    let (a, cwd, env_session): (Vec<&str>, PathBuf, Option<String>) = (a.to_vec(), cwd.to_path_buf(), env_session.map(str::to_owned));
    match a.as_slice() {
        ["tell", run, rest @ ..] => {
            if env_session.is_some() {
                return Err(CptError::people_only("cpt tell is the operator's; a session talks with talk_send"));
            }
            let (mut carries, mut nothing, mut rest) = (Vec::new(), false, rest);
            loop {
                match rest {
                    ["--carries", c, tail @ ..] => (carries, rest) = ([carries, vec![c.to_string()]].concat(), tail),
                    ["--carries-nothing", tail @ ..] => (nothing, rest) = (true, tail),
                    _ => break,
                }
            }
            if rest.is_empty() || (carries.is_empty() != nothing) {
                return Err(CptError::usage(
                    "usage: cpt tell <run> (--carries <owner>:<agreement>... | --carries-nothing) <text>...: \
                             say what the words carry of other compartments, or that they carry nothing",
                ));
            }
            let root = root_of(None, &cwd)?;
            let r = cpt::life::run_info(&root, run)?.ok_or_else(|| CptError::not_found(format!("no run '{run}'; cpt sessions lists them")))?;
            let today = cpt::clock::today(&root)?;
            let carried = cpt::mail::declared(&root, &r.compartment, &carries, &today)?;
            let id = cpt::mail::tell(&root, run, &rest.join(" "), &carried, &caller())?;
            print_json("cpt.tell/1", &json!({ "schema": "cpt.tell/1", "run": run, "message": id, "carries": carried }));
            Ok(ExitCode::SUCCESS)
        }
        // cpt's own agent, for an LLM's API; started by cpt run (see cpt::agent).
        _ => Err(usage_of(&a)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_launch_says_what_it_waits_for_only_when_it_waits() {
        // Work that ends only once it was said that it is slow.
        let (said, heard) = std::sync::mpsc::channel();
        let out = saying_if_slow(Duration::from_millis(1), move || said.send(()).unwrap(), || heard.recv_timeout(Duration::from_secs(20)).map(|()| 7));
        assert_eq!(out, Ok(7));
        // Quick work, a failure too: nothing is said, and nobody waits for the time to pass.
        let started = Instant::now();
        let out: Result<(), &str> = saying_if_slow(Duration::from_secs(600), || panic!("said of quick work"), || Err("failed"));
        assert_eq!(out, Err("failed"));
        assert!(started.elapsed() < Duration::from_secs(60));
    }
}
