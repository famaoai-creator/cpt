//! `cpt send`, `cpt queue`, `cpt store`, `cpt dialog`, `cpt settings`, `cpt channel` and `cpt dispatch`.

use crate::*;

/// `cpt send`: envelopes. A person at a terminal sends at once; a program's envelope waits
/// for a rule or the person; a session writes one with the cpt tool `send`.
pub(crate) fn send_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    let config = config_folder()?;
    let now = cpt::clock::now_unix();
    let deliver_as = |e: &cpt::channel::Envelope, who: &str| -> Result<ExitCode, CptError> {
        let subject = format!("{}:{}", e.compartment, e.id);
        let matter = e.matter_now(&root).map_err(CptError::refused)?;
        let a = e.ask(&subject, matter.as_ref(), e.flags(&state));
        if let Some(why) = cpt::channel::refusal(&root, e)? {
            return Err(CptError::refused(why));
        }
        if let Some(why) = e.held(&state) {
            return Err(CptError::refused(format!("{why}; cpt filter list --compartment {} shows it", e.compartment)));
        }
        let dir = cpt::channel::channel_of(&root, &e.compartment, &e.channel)?.0;
        let task = key_task(&cpt::channel::envelope_path(&dir, &e.id), &format!("it is sent on the channel '{}' to {}", e.channel, e.to));
        let (by, by_rule) = person_or_rule(who, &a, env_session, &root, Some((&e.compartment, task)))?;
        let posted = cpt::channel::deliver(&root, &state, &config, e, &by, now)?;
        if !by_rule {
            told_queue(&root, &state, &format!("send:{subject}"), "send", &by);
        }
        print_json("cpt.send/1", &json!({ "envelope": e.id, "sent": true, "posted": posted, "by": by }));
        Ok(ExitCode::SUCCESS)
    };
    let scoped_compartment =
        || -> Result<cpt::CompartmentId, String> { locate(cwd, cwd)?.location.compartment().cloned().ok_or("run this inside the intended compartment".into()) };
    match args {
        [] | ["list"] => {
            // A session sees its own compartment's envelopes only.
            let mut rows = Vec::new();
            for (e, _) in cpt::channel::pending(&root, &state)?.into_iter().filter(|(e, _)| env_session.is_none_or(|s| s == e.compartment.as_str())) {
                let dir = cpt::channel::channel_of(&root, &e.compartment, &e.channel).map(|x| x.0).ok();
                // Its exact text is approved at the terminal (cpt send inspect), not from the queue.
                let exact = e.exact_review || cpt::channel::channel_of(&root, &e.compartment, &e.channel).map(|(_, ch)| ch.exact_review).unwrap_or(true);
                let carries = match &dir {
                    Some(d) => cpt::origin::of_path(&root, &cpt::channel::envelope_path(d, &e.id))?
                        .into_iter()
                        .filter(|x| x.owner != e.compartment)
                        .collect::<Vec<_>>(),
                    None => Vec::new(),
                };
                rows.push(json!({ "envelope": e.id, "compartment": e.compartment, "channel": e.channel, "to": e.to, "thread": e.thread,
                                  "by": e.by, "chars": e.text.chars().count(), "carries": carries, "exact_review": exact }));
            }
            print_json("cpt.send-list/1", &json!({ "items": rows }));
            Ok(ExitCode::SUCCESS)
        }
        ["draft-work", channel, to, work, criterion] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt send draft-work is for an operator process"));
            }
            let c = scoped_compartment()?;
            let place = cpt::work::place(Some(&c), cwd)?;
            let criterion = criterion.parse::<usize>().map_err(|_| "criterion must be an artifact index")?;
            let e = cpt::channel::draft_work(&place, &state, channel, to, work, criterion, &caller(), now)?;
            print_json("cpt.send/1", &json!({ "envelope": e.id, "sent": false, "artifact": e.artifact }));
            Ok(ExitCode::SUCCESS)
        }
        ["status", id] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt send status is for an operator process"));
            }
            let c = scoped_compartment()?;
            let (_, e) = cpt::channel::load_envelope(&root, &c, id)?;
            let fate = cpt::channel::fates(&state, &c)?.remove(*id).ok_or("envelope has no recorded status")?;
            print_json(
                "cpt.send-status/1",
                &json!({
                    "id": id, "compartment": c, "channel": e.channel,
                    "to": e.to, "thread": e.thread, "text_sha256": audit::sha256_hex(e.text.as_bytes()), "artifact": e.artifact, "fate": fate,
                }),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["inspect", id] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt send inspect is for an operator process"));
            }
            let c = scoped_compartment()?;
            print_json("cpt.send-review/1", &cpt::channel::inspect(&root, &state, &config, &c, id)?);
            Ok(ExitCode::SUCCESS)
        }
        ["reconcile", id, receipt] => {
            let c = scoped_compartment()?;
            // The person who checked the channel, or a program by a send rule that names
            // it (what = ["reconcile"]).
            let (_, e) = cpt::channel::load_envelope(&root, &c, id)?;
            let subject = format!("{c}:{id}");
            let a = cpt::autonomy::Ask {
                decision: "send",
                compartment: c.as_str(),
                subject: &subject,
                what: "reconcile",
                to: Some(&e.channel),
                ..Default::default()
            };
            let (by, _) = person_or_rule("cpt send reconcile", &a, env_session, &root, None)?;
            cpt::channel::reconcile(&root, &state, &c, id, receipt, &by, now)?;
            print_json("cpt.send/1", &json!({"envelope": id, "sent": true, "posted": receipt, "by": by, "reconciled": true}));
            Ok(ExitCode::SUCCESS)
        }
        ["confirm", id, digest, expires] => {
            people_only("cpt send confirm", env_session)?;
            let c = scoped_compartment()?;
            let (_, e) = cpt::channel::load_envelope(&root, &c, id)?;
            let by = caller();
            let expires = expires.parse::<i64>().map_err(|_| "review expiry must be a Unix timestamp")?;
            let posted = cpt::channel::deliver_reviewed(&root, &state, &config, &e, digest, expires, &by, now)?;
            print_json("cpt.send/1", &json!({"envelope": id, "sent": true, "posted": posted, "by": by}));
            Ok(ExitCode::SUCCESS)
        }
        ["deliver", id] => {
            let c = cpt::channel::find(&root, &state, id)?;
            let (_, e) = cpt::channel::load_envelope(&root, &c, id)?;
            deliver_as(&e, "cpt send deliver")
        }
        ["withdraw", id] => {
            let c = cpt::channel::find(&root, &state, id)?;
            if env_session.is_some_and(|s| s != c.as_str()) {
                return Err(CptError::refused(format!("this session acts for '{}', not '{c}'", env_session.unwrap_or_default())));
            }
            let by = match env_session {
                Some(s) => format!("session:{s}"),
                None => caller(),
            };
            cpt::channel::withdraw(&root, &state, &c, id, &by, now)?;
            print_json("cpt.send/1", &json!({ "envelope": id, "withdrawn": true, "by": by }));
            Ok(ExitCode::SUCCESS)
        }
        [channel, to, rest @ ..] => {
            let (draft, channel, to, rest) = if *channel == "--prepare" {
                let [target, rest @ ..] = rest else { return Err(CptError::usage("usage: cpt send --prepare <channel> <to> --ref <stable-id> --file <path>")) };
                if env_session.is_some() || under_a_session() {
                    return Err(cpt::CptError::people_only("cpt send --prepare is for an operator process"));
                }
                (true, *to, *target, rest)
            } else {
                (false, *channel, *to, rest)
            };
            let (mut text, mut thread, mut file, mut reference) = (None, None, None, None);
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match (*a, it.next()) {
                    ("--text", Some(t)) => text = Some(t.to_string()),
                    ("--file", Some(f)) => {
                        let p = std::fs::canonicalize(cwd.join(f)).map_err(|e| format!("cannot read {f}: {e}"))?;
                        file = Some(p);
                    }
                    ("--thread", Some(t)) => thread = Some(*t),
                    ("--ref", Some(r)) if draft => reference = Some(*r),
                    _ => return Err(usage_of(&["send"])),
                }
            }
            let here = locate(cwd, cwd)?;
            let Some(compartment) = here.location.compartment().cloned() else { return Err("run cpt send inside the compartment's folder".into()) };
            if env_session.is_some_and(|x| x != compartment.as_str()) {
                return Err(CptError::refused(format!("this session acts for '{}', not '{compartment}'", env_session.unwrap_or_default())));
            }
            if env_session.is_some() && std::env::var("CPT_RUN").is_err() {
                return Err("a session's envelope carries what the session read: CPT_RUN is not set here, so cpt cannot tell".into());
            }
            let mut origin = match (env_session, std::env::var("CPT_RUN").ok()) {
                (Some(_), Some(run)) => cpt::origin::of_session(&root, &run)?,
                _ => cpt::origin::Origin::new(),
            };
            // The words of a file carry what the file carries; and only the compartment's own.
            if let Some(p) = &file {
                let own = cpt::channel::channel_of(&root, &compartment, channel)?.0.canonicalize().map_err(|e| e.to_string())?;
                if !p.starts_with(&own) || locate(p, cwd)?.location.compartment() != Some(&compartment) {
                    return Err(format!("--file takes a file of '{compartment}' ({}): copy what is meant to go out there first", own.display()).into());
                }
                origin.extend(cpt::origin::of_path(&root, p)?);
                if text.is_some() {
                    return Err("choose --text or --file".into());
                }
                let bytes = cpt::work::read_artifact(p)?;
                text = Some(String::from_utf8(bytes).map_err(|_| "send file must be UTF-8")?);
            }
            let text = text.ok_or_else(|| usage_of(&["send"]))?;
            let by = match (env_session, std::env::var("CPT_RUN").ok()) {
                (Some(_), Some(run)) => format!("run:{run}"),
                _ => caller(),
            };
            let e = if draft {
                let reference = reference.ok_or("--prepare requires a stable --ref")?;
                cpt::channel::compose_draft(&root, &state, &compartment, channel, to, thread, &text, origin, &by, now, reference)?
            } else {
                cpt::channel::compose(&root, &state, &compartment, channel, to, thread, &text, origin, &by, now)?
            };
            if draft || env_session.is_some() || under_a_session() {
                print_json("cpt.send/1", &json!({ "envelope": e.id, "sent": false, "waits_for": "the person or a rule" }));
                return Ok(ExitCode::SUCCESS);
            }
            match deliver_as(&e, "cpt send") {
                Ok(code) => Ok(code),
                Err(why) => {
                    print_json("cpt.send/1", &json!({ "envelope": e.id, "sent": false, "why": why.message, "waits_for": "the person (cpt queue) or a rule" }));
                    Ok(ExitCode::from(1))
                }
            }
        }
        _ => Err(usage_of(&["send"])),
    }
}

/// `--since`: a time ago (`24h`, `7d`), a day (`2026-12-01`), or an RFC 3339 time; as RFC
/// 3339 (UTC), which is how the records compare.
pub(crate) fn since_arg(d: &str) -> Result<String, CptError> {
    let ago = |n: &str, unit: i64| n.parse::<i64>().ok().filter(|n| *n >= 0).map(|n| cpt::clock::rfc3339(cpt::clock::now_unix() - n * unit));
    let v = match (d.strip_suffix('h'), d.strip_suffix('d')) {
        (Some(n), _) => ago(n, 3600),
        (_, Some(n)) => ago(n, 86_400),
        _ if cpt::clock::is_date(d) => Some(format!("{d}T00:00:00Z")),
        _ if d.len() >= 20 && cpt::clock::is_date(&d[..10]) && d.as_bytes()[10] == b'T' => Some(d.to_owned()),
        _ => None,
    };
    v.ok_or_else(|| CptError::usage(format!("--since {d:?}: give a time ago (24h, 7d), a day (2026-12-01) or an RFC 3339 time")))
}

/// `cpt queue`: what waits on the person, in one queue.
pub(crate) fn queue_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    let config = config_folder()?;
    let now = cpt::clock::now_unix();
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt queue is the person's queue; a session asks with the cpt tool ask_person"));
    }
    match args {
        [] | ["list"] | ["list", "--all"] => {
            // A loop that stopped is something to know (a loops.toml cpt cannot read is
            // left to cpt loop status to say).
            let _ = cpt::loops::inform_stalled(&state, &config, now);
            let mut qs = cpt::queue::sync(&root, &state, now)?;
            if !args.contains(&"--all") {
                qs.retain(|q| q.state == cpt::queue::State::Open);
            }
            let mut batch = cpt::queue::AnswerBatch::load(&root, &state, &config).ok();
            let replaces = cpt::proposal::replaces(&root, &state)?;
            let items: Vec<_> = qs
                .iter()
                .map(|q| {
                    let mut row = cpt::queue::at_terminal(q);
                    if let Some(old) = replaces.get(&q.subject) {
                        row["replaces"] = json!(old);
                    }
                    if q.kind == cpt::queue::Kind::Answer {
                        row["automation"] = cpt::queue::automation(batch.as_mut(), q, now);
                        if let Some(answer) = &q.answer {
                            row["answer_source"] = json!(cpt::queue::answer_source(answer));
                        }
                    }
                    row
                })
                .collect();
            print_json("cpt.queue/1", &json!({ "items": items }));
            Ok(ExitCode::SUCCESS)
        }
        ["answer", id, word, note @ ..] => {
            people_only("cpt queue answer", env_session)?;
            cpt::queue::sync(&root, &state, now)?;
            // `--remember <scope>` is found wherever it is given after the question (the
            // console passes its flags before the answer's words): decisions like this one
            // are a rule's from then on (cpt::remember). The rule is derived and checked
            // before anything is answered, so a scope the decision has no use for is
            // refused with the answer not yet given; it is written after the answer stands.
            let mut words: Vec<&str> = std::iter::once(*word).chain(note.iter().copied()).collect();
            let remember = flag_in(&mut words, "--remember", "a scope: once, task, connection or always")?;
            // `--days <n>`: what a proposed change of a label adds is given for that long only.
            let until = match flag_in(&mut words, "--days", "a number of days")? {
                Some(n) => Some(cpt::frame::lent::Term::days("", n.parse().map_err(|_| CptError::usage("--days is a number"))?, now)?.until),
                None => None,
            };
            let remember = remember.map(cpt::remember::scope).transpose().map_err(CptError::usage)?.flatten();
            let Some((&word, note)) = words.split_first() else {
                return Err(usage_of(&["queue", "answer"]));
            };
            let derived = match remember {
                Some(scope) => {
                    let q = cpt::queue::get(&state, id)?;
                    let rule = cpt::remember::rule_for(&root, &config, &q, word, scope).map_err(CptError::refused)?;
                    // The very rule there already is what remembering means: nothing to write.
                    let id_of = cpt::autonomy::rule_id(&rule);
                    let there = cpt::autonomy::load(&config).map(|p| p.rules.iter().any(|r| r.id == id_of)).unwrap_or(false);
                    if !there {
                        cpt::proposal::rules_fit(&config, &cpt::proposal::rule_text(&rule).map_err(CptError::refused)?).map_err(CptError::refused)?;
                    }
                    Some((scope, rule, there))
                }
                None => None,
            };
            // An answer recorded under ledger.toml, or a decision whose effect runs what the
            // operator's files declare: told when they changed since they were accepted, as
            // cpt decisions decide tells.
            if cpt::queue::get(&state, id).is_ok_and(|q| q.decides.is_some() || q.kind == cpt::queue::Kind::Decide) {
                crate::extensions_ok(cwd, env_session)?;
            }
            let by = cpt::work::actor(true, None);
            let mut v = cpt::queue::answer_until(&root, &state, &config, id, word, &note.join(" "), &by, "terminal", now, until)?;
            if let Some((scope, rule, there)) = derived {
                let written = if there {
                    Ok(json!({ "rule": cpt::autonomy::rule_id(&rule), "mode": "live", "already_there": true }))
                } else {
                    cpt::proposal::write_rule(&root, &config, &state, &rule, &by)
                };
                v["remember"] = cpt::remember::reported(&rule, scope, written);
            }
            print_json("cpt.queue-answer/1", &v);
            Ok(ExitCode::SUCCESS)
        }
        ["post"] => {
            crate::extensions_ok(cwd, env_session)?;
            cpt::queue::sync(&root, &state, now)?;
            print_json("cpt.queue-post/1", &json!({ "items": cpt::queue::post(&root, &state, &config, &cpt::autonomy::load(&config)?)? }));
            Ok(ExitCode::SUCCESS)
        }
        ["auto"] => {
            print_json("cpt.queue-auto/1", &json!({ "items": answer_by_rules(&root, None,true)? }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["queue"])),
    }
}

/// The JSON request of `cpt store` / `cpt dialog`: `--in <file>`, else standard input (when
/// it is not a terminal). Whether it came from a file (standard input is then free for the
/// person).
pub(crate) fn request_of(args: &[&str]) -> Result<(serde_json::Value, bool), CptError> {
    use std::io::IsTerminal;
    let limit = cpt::store::MAX_REQUEST;
    let over = |e: std::io::Error, file: Option<&str>| match (cpt_client::files::too_large(&e), file) {
        (Some(_), _) => "the request is larger than 16 MiB".to_owned(),
        (None, Some(f)) => format!("{f}: {e}"),
        (None, None) => e.to_string(),
    };
    let (bytes, file) = match args {
        [] => {
            if std::io::stdin().is_terminal() {
                return Err(CptError::usage("usage: the request is JSON on standard input, or --in <file>"));
            }
            (cpt_client::files::read_at_most(std::io::stdin().lock(), limit).map_err(|e| over(e, None))?, false)
        }
        ["--in", f] => {
            let file = std::fs::File::open(f).map_err(|e| format!("{f}: {e}"))?;
            (cpt_client::files::read_at_most(file, limit).map_err(|e| over(e, Some(f)))?, true)
        }
        _ => return Err(CptError::usage("usage: cpt store|dialog [--in <file>] (the request is JSON)")),
    };
    Ok((serde_json::from_slice(&bytes).map_err(|e| format!("the request is not JSON: {e}"))?, file))
}

pub(crate) fn operator_program(what: &str, env_session: Option<&str>) -> Result<(), CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only(format!(
            "{what} is the operator's: for programs built on cpt, not for a session (a session keeps its work in its compartment and asks with ask_person)"
        )));
    }
    Ok(())
}

/// `cpt store`: an extension's state (cpt.store/1).
pub(crate) fn store_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    // The operator's gate, started by cpt inside a session's tool calls, comes with a grant
    // (cpt::store::Grant); every other caller is an operator program.
    // A request that cannot be read carries no grant: a session is told it is not its.
    let (v, _) = request_of(args).or_else(|e| {
        operator_program("cpt store", env_session)?;
        Err(e)
    })?;
    if v.get("grant").is_none() {
        operator_program("cpt store", env_session)?;
    }
    let r: cpt::store::Request = serde_json::from_value(v).map_err(|e| CptError::usage(format!("not a cpt.store/1 request: {e}")))?;
    if r.schema != "cpt.store/1" {
        return Err(CptError::usage(format!("not a cpt.store/1 request (schema {:?})", r.schema)));
    }
    let config = config_folder()?;
    let state = state_folder()?;
    let grant = r.grant.as_deref().map(|t| cpt::store::redeem(&state, t)).transpose()?;
    if let Some(g) = &grant {
        g.covers(&r)?;
    }
    let root = match &grant {
        Some(g) => g.root.clone(),
        None => root_of(None, cwd)?,
    };
    let reg = cpt::store::registered(&config, &r.ext)?;
    cpt::ext::registration_accepted(&state, &reg, grant.is_none() && person(env_session))?;
    cpt::store::scope_ok(&reg, &r.scope, &root)?;
    let state = cpt::store::state_for(&state, &root, &r.scope, r.tree_local)?;
    let answer = cpt::store::recorded(&config, &state, &root, &r)?;
    let held = answer.get("committed") != Some(&json!(false));
    print_json("cpt.store/1", &answer);
    Ok(if held { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `cpt dialog`: an extension's questions to the person, and surfaces (cpt.dialog/1).
pub(crate) fn dialog_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    operator_program("cpt dialog", env_session)?;
    let (v, from_file) = request_of(args)?;
    let r: cpt::dialog::Request = serde_json::from_value(v).map_err(|e| CptError::usage(format!("not a cpt.dialog/1 request: {e}")))?;
    if r.schema != "cpt.dialog/1" {
        return Err(CptError::usage(format!("not a cpt.dialog/1 request (schema {:?})", r.schema)));
    }
    let root = root_of(None, cwd)?;
    let config = config_folder()?;
    let state = state_folder()?;
    let reg = cpt::store::registered(&config, &r.ext)?;
    cpt::ext::registration_accepted(&state, &reg, person(env_session))?;
    let now = cpt::clock::now_unix();
    let id = || r.id.as_deref().ok_or_else(|| format!("{} needs id", r.op));
    let answer = match r.op.as_str() {
        "ask" | "inform" => {
            let q = cpt::dialog::put(&root, &state, &reg, &r, now)?;
            // The person is here: asked now. Else it waits in the queue.
            if from_file && person(env_session) {
                let by = cpt::work::actor(true, None);
                let stdin = std::io::stdin();
                let mut input = stdin.lock();
                match cpt::dialog::at_terminal(&root, &state, &config, &q, &by, &mut input, &mut std::io::stderr(), now)? {
                    Some(v) => v,
                    None => cpt::dialog::view(&q),
                }
            } else {
                cpt::dialog::view(&q)
            }
        }
        "status" => cpt::dialog::view(&cpt::dialog::own(&root, &state, &reg, id()?)?),
        "pending" => json!({ "items": cpt::dialog::pending(&root, &state, &reg)? }),
        "answer" => {
            let word = r.word.as_deref().unwrap_or_default();
            cpt::dialog::answer(&root, &state, &config, &reg, id()?, word, r.note.as_deref().unwrap_or_default(), now)?
        }
        other => return Err(format!("unknown dialog op {other:?}: {}", cpt::dialog::OPS.join(", ")).into()),
    };
    print_json("cpt.dialog/1", &answer);
    Ok(ExitCode::SUCCESS)
}

/// `cpt settings <ext>`: an extension's settings, as the person wrote them (read only).
pub(crate) fn settings_cmd(args: &[&str], env_session: Option<&str>, _cwd: &Path) -> Result<ExitCode, CptError> {
    operator_program("cpt settings", env_session)?;
    let config = config_folder()?;
    match args {
        [] | ["list"] => {
            let items: Vec<serde_json::Value> = cpt::store::all_registered(&config)?
                .into_iter()
                .map(|r| json!({ "ext": r.name, "scopes": r.scopes, "surface": r.surface, "file": r.file, "sha256": r.sha256 }))
                .collect();
            print_json("cpt.settings/1", &json!({ "items": items, "backend": cpt::store::dialect(&config)?.word() }));
        }
        [name] => {
            let r = cpt::store::registered(&config, name)?;
            cpt::ext::registration_accepted(&state_folder()?, &r, person(env_session))?;
            print_json(
                "cpt.settings/1",
                &json!({ "ext": r.name, "settings": r.settings, "scopes": r.scopes, "surface": r.surface, "file": r.file, "sha256": r.sha256,
                                                   "uses": r.uses.keys().collect::<Vec<_>>(), "backend": cpt::store::dialect(&config)?.word() }),
            );
        }
        _ => return Err(usage_of(&["settings"])),
    }
    Ok(ExitCode::SUCCESS)
}

/// `cpt channel list | poll`: the compartments' channels; one round of the three flows.
pub(crate) fn channel_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    if env_session.is_some() || under_a_session() {
        return Err(CptError::people_only("cpt channel is the operator's; a session uses the cpt tools send and ask_person"));
    }
    let root = root_of(None, cwd)?;
    match args {
        [] | ["list"] => {
            let mut rows = Vec::new();
            for c in cpt::intake::compartments(&root)? {
                for (name, ch) in &c.label.channel {
                    rows.push(json!({ "compartment": c.id, "channel": name, "kind": ch.kind, "to": ch.to, "listen": ch.listen,
                                      "questions": ch.questions.is_some(), "inbox": ch.inbox, "converse": ch.converse }));
                }
            }
            print_json("cpt.channels/1", &json!({ "items": rows }));
            Ok(ExitCode::SUCCESS)
        }
        ["message", c, line] => {
            let line: u64 = line.parse().map_err(|_| "cpt channel message <compartment> <audit line>: a number")?;
            print_json(cpt::channel::MESSAGE_SCHEMA, &cpt::channel::message(&root, line, &cpt::CompartmentId::new(c)?)?);
            Ok(ExitCode::SUCCESS)
        }
        ["check"] => {
            // What a person sets up for a channel, step by step: is each step there?
            let config = config_folder()?;
            let policy = cpt::autonomy::load(&config)?;
            let compartments = cpt::intake::compartments(&root)?;
            let shared = cpt::channel::contested(&compartments);
            let store = cpt::secrets::Store::host(&config)?;
            let programs = cpt::channel::Programs::load(&config)?;
            let mut rows = Vec::new();
            let mut ok = true;
            for c in &compartments {
                for (name, ch) in &c.label.channel {
                    let mut problems = Vec::new();
                    if let Some(t) = &ch.token {
                        if store.get(&c.id, t).is_err() {
                            problems.push(format!("its token is not stored: cpt secret set {} {t}", c.id));
                        }
                    }
                    if let Some(b) = ch.backend.as_deref().filter(|b| !programs.backend.contains_key(*b)) {
                        problems.push(format!("no [backend.{b}] in {}", config.join(cpt::channel::CHANNELS_FILE).display()));
                    }
                    for p in ch.listen.iter().chain(&ch.questions).filter(|p| shared.contains(&cpt::channel::place_key(ch, p))) {
                        problems.push(format!("{p} is also read by another compartment's channel: cpt reads it for none of them"));
                    }
                    let via = format!("{}/{name}", c.id);
                    let rules: Vec<&str> = policy
                        .rules
                        .iter()
                        .filter(|e| {
                            e.covers("send")
                                && (e.rule.compartment.is_empty() || e.rule.compartment == c.id.as_str())
                                && (e.rule.to.is_empty() || e.rule.to.contains(name))
                        })
                        .map(|e| e.id.as_str())
                        .collect();
                    let answers: Vec<&String> = policy.via.iter().filter(|v| v.channel == via).flat_map(|v| &v.decisions).collect();
                    let dialog_choices: Vec<_> = policy.via.iter().filter(|v| v.channel == via).flat_map(|v| &v.dialog_choices).collect();
                    if !answers.is_empty() && ch.questions.is_none() {
                        problems.push("[[via]] names it, but it takes no questions (questions, person)".into());
                    }
                    ok &= problems.is_empty();
                    rows.push(json!({ "channel": via, "kind": ch.kind, "sends_to": ch.to, "questions": ch.questions, "listens": ch.listen,
                                      "send_rules": rules, "answers_here": answers, "dialog_choices": dialog_choices, "problems": problems }));
                }
            }
            let unmatched = cpt::autonomy::unmatched(&policy, &compartments);
            ok &= unmatched.is_empty();
            print_json("cpt.channel-check/1", &json!({ "ok": ok, "items": rows, "policy": unmatched }));
            Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["poll"] => {
            let config = config_folder()?;
            let state = state_folder()?;
            let policy = cpt::autonomy::load(&config)?;
            print_json("cpt.channel-poll/1", &flows_tick(&root, &config, &state, &policy)?);
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["channel"])),
    }
}

/// `cpt intake dispatch`: the classifiers' proposals; a person sends an item on or keeps it.
pub(crate) fn dispatch_cmd(args: &[&str], env_session: Option<&str>, cwd: &Path) -> Result<ExitCode, CptError> {
    let root = root_of(None, cwd)?;
    let state = state_folder()?;
    match args {
        [] | ["list"] => {
            print_json("cpt.intake-dispatch/1", &json!(cpt::classify::proposals(&root, &state)?));
            return Ok(ExitCode::SUCCESS);
        }
        [item, "--keep"] => {
            let by = dispatch_by(item, "keep", &root, env_session)?;
            print_json("cpt.intake-dispatch/1", &cpt::classify::decide(&root, &state, item, cpt::classify::Decide::Keep, &by)?);
        }
        [item, to] if !to.starts_with("--") => {
            let by = dispatch_by(item, to, &root, env_session)?;
            let to = cpt::CompartmentId::new(to)?;
            print_json("cpt.intake-dispatch/1", &cpt::classify::decide(&root, &state, item, cpt::classify::Decide::To(to), &by)?);
        }
        _ => return Err(usage_of(&["intake", "dispatch"])),
    }
    Ok(ExitCode::SUCCESS)
}

/// Take `name` and the value after it out of an answer's words, wherever they are among them.
fn flag_in<'a>(words: &mut Vec<&'a str>, name: &str, needs: &str) -> Result<Option<&'a str>, CptError> {
    let Some(at) = words.iter().position(|w| *w == name) else { return Ok(None) };
    if words.iter().filter(|w| **w == name).count() > 1 {
        return Err(CptError::usage(format!("{name} is given once")));
    }
    let Some(value) = words.get(at + 1).copied().filter(|v| !v.starts_with("--")) else {
        return Err(CptError::usage(format!("{name} needs {needs}")));
    };
    words.drain(at..at + 2);
    Ok(Some(value))
}
