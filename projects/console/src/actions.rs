//! Doing what the person chose, after checking it again here: a face sends an action, never
//! a command line. Only these run:
//!
//! * `answer`: an extension's question, through `cpt dialog` as the registered surface
//!   (cpt checks it is one the surface may answer: never cpt's own decisions).
//! * `terminal`: a terminal opens in the compartment's folder with one of a few person's
//!   commands; the person answers cpt there (cpt checks it is a person at a terminal).
//! * `cpt`: `stop` or `hold`, with the reason the person gave (what an outside tool may do).
//! * `person`: one of the person's commands ([`PERSON`]), with the console's grant.
//! * `program`: a program panel's own action, only when the panel offers it now
//!   ([`program_input`]).
//!
//! * `rule`: a rule for one decision in one compartment, in the shadow, proposed as anyone may
//!   (`cpt autonomy propose`); the person applies it from their queue.
//!
//! `go`, `open`, `copy` and `review` are the face's own.

use crate::extension::Extensions;
use crate::model::Action;
use crate::source::Source;
use crate::terminal::open_terminal;
use serde_json::{json, Value};

fn token_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:@/-".contains(c))
}

fn text_ok(s: &str, what: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if t.chars().count() > 2000 || t.chars().any(|c| c.is_control() && c != '\n') {
        return Err(format!("{what}: up to 2000 characters of text"));
    }
    Ok(t.to_owned())
}

/// The person's commands a terminal may be opened with: (words, how many ids follow).
const TERMINAL: &[(&[&str], usize)] = &[
    (&[], 0),
    (&["queue"], 0),
    (&["sessions"], 0),
    (&["work", "review"], 1),
    (&["ext", "status"], 0),
    (&["ext", "accept"], 0),
    (&["decisions", "list"], 0),
    (&["decisions", "show"], 2),
    (&["send", "inspect"], 1),
    // The values are typed unseen in that terminal: they never pass through the console.
    (&["secret", "setup"], 1),
];

/// Whether `argv` is one of the terminal's commands.
pub fn terminal_ok(argv: &[String]) -> Result<(), String> {
    for (words, ids) in TERMINAL {
        if argv.len() == words.len() + ids && argv.iter().zip(words.iter()).all(|(a, w)| a == w) && argv[words.len()..].iter().all(|x| token_ok(x)) {
            return Ok(());
        }
    }
    Err(format!(
        "a terminal is not opened for `cpt {}`: only {}",
        argv.join(" "),
        TERMINAL.iter().map(|(w, n)| format!("cpt {}{}", w.join(" "), " <id>".repeat(*n))).collect::<Vec<_>>().join(", ")
    ))
}

/// Whether `argv` (without the reason) is a command the console runs for the person.
pub fn cpt_ok(argv: &[String]) -> Result<&'static str, String> {
    match argv.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["stop", run, "--reason"] if token_ok(run) => Ok("cpt.stop/1"),
        ["hold", scope, "--reason"] if token_ok(scope) => Ok("cpt.hold/1"),
        _ => Err(format!("the console does not run `cpt {}` (only stop and hold, with a reason)", argv.join(" "))),
    }
}

/// The shell line the terminal runs.
pub fn script(src: &Source, argv: &[String], compartment: Option<&str>) -> Result<String, String> {
    terminal_ok(argv)?;
    let dir = match compartment {
        Some(c) => src.folder(c).ok_or(format!("no compartment {c}"))?.to_path_buf(),
        None => src.root.clone(),
    };
    crate::terminal::render(
        dir.to_str().ok_or("terminal directory must be Unicode")?,
        src.exe.to_str().ok_or("terminal program must be Unicode")?,
        argv,
        cfg!(windows),
    )
}

/// A person's command the console runs: its words, how many ids follow, the flags it may
/// be given (and which of them repeat), how many words may follow, and whether it runs in
/// the compartment's folder.
pub struct PersonCmd {
    pub words: &'static [&'static str],
    pub ids: usize,
    pub flags: &'static [&'static str],
    pub multi: &'static [&'static str],
    pub tail: usize,
    pub in_compartment: bool,
}

const fn pc(
    words: &'static [&'static str],
    ids: usize,
    flags: &'static [&'static str],
    multi: &'static [&'static str],
    tail: usize,
    in_compartment: bool,
) -> PersonCmd {
    PersonCmd { words, ids, flags, multi, tail, in_compartment }
}

/// The person's commands the console runs, and nothing else.
pub const PERSON: &[PersonCmd] = &[
    pc(&["queue", "answer"], 1, &["--remember"], &[], 2, false),
    pc(&["work", "review"], 1, &["--verdict", "--note"], &["--answer"], 0, true),
    pc(&["ext", "accept"], 0, &[], &[], 0, false),
    // Only what the page showed (`cpt ext changes` gives the fingerprint).
    pc(&["ext", "accept", "--shown"], 1, &[], &[], 0, false),
    pc(&["agenda", "add"], 0, &["--compartment", "--title", "--at", "--end", "--kind", "--note"], &["--ref"], 0, false),
    pc(&["agenda", "change"], 1, &["--title", "--at", "--end", "--kind", "--note"], &["--ref"], 0, false),
    pc(&["agenda", "done"], 1, &["--reason"], &[], 0, false),
    pc(&["agenda", "reopen"], 1, &["--reason"], &[], 0, false),
    pc(&["agenda", "cancel"], 1, &["--reason"], &[], 0, false),
    pc(&["agenda", "accept"], 1, &["--title", "--at", "--end", "--kind", "--note"], &[], 0, false),
    pc(&["agenda", "decline"], 1, &["--reason"], &[], 0, false),
    pc(&["unhold"], 1, &[], &[], 0, false),
    // A sampled decision checked: `cpt autonomy check <n> agree|disagree [--note ...]`.
    pc(&["autonomy", "check"], 2, &["--note"], &[], 0, false),
    // A rule made live from the shadow, or put back; the first policy; what the panels for
    // making full use of cpt offer (`src/panels/master.rs`).
    pc(&["autonomy", "mode"], 2, &[], &[], 0, false),
    pc(&["autonomy", "remove"], 1, &[], &[], 0, false),
    pc(&["autonomy", "init"], 0, &["--owner", "--template", "--tz"], &[], 0, false),
    pc(&["matter", "abandon"], 1, &["--reason"], &[], 0, false),
    pc(&["act", "settle"], 2, &["--reason"], &[], 0, false),
    pc(&["knowledge", "promote"], 2, &["--as"], &[], 0, false),
    pc(&["mcp", "revoke"], 1, &[], &[], 0, false),
    pc(&["stop"], 1, &["--reason"], &[], 0, false),
    pc(&["hold"], 1, &["--reason"], &[], 0, false),
    pc(&["release"], 1, &["--reason"], &[], 0, true),
    pc(&["decisions", "raise"], 0, &["--title", "--subject", "--ref"], &[], 1, true),
    pc(&["decisions", "propose"], 2, &["--value", "--reason"], &[], 0, true),
    pc(&["decisions", "decide"], 2, &["--value", "--by", "--role", "--at", "--via", "--supersedes", "--change", "--reason"], &["--evidence"], 0, true),
    pc(&["decisions", "confirm"], 2, &["--at", "--by", "--via"], &["--evidence"], 0, true),
    pc(&["decisions", "reopen"], 2, &["--at", "--reason"], &[], 0, true),
    pc(&["decisions", "withdraw"], 2, &["--at", "--reason"], &[], 0, true),
    pc(&["decisions", "correct"], 2, &["--reason", "--title", "--value", "--by", "--at", "--via"], &["--evidence"], 0, true),
    pc(&["capture-camera", "select"], 1, &[], &[], 1, true),
    pc(&["capture-camera", "probe"], 0, &["--device"], &[], 1, true),
    pc(&["capture-camera", "start", "--video"], 0, &["--minutes"], &[], 1, true),
    pc(&["capture-camera", "start"], 0, &["--minutes"], &[], 1, true),
    pc(&["capture-camera", "start"], 1, &["--minutes"], &[], 0, true),
    pc(&["capture-camera", "capture"], 1, &[], &[], 0, true),
    pc(&["capture-camera", "snapshot"], 1, &[], &[], 0, true),
    pc(&["capture-camera", "stop"], 1, &[], &[], 0, true),
    pc(&["capture-camera", "done"], 1, &[], &[], 0, true),
];

/// An id or a value given to cpt: text, not a flag.
fn word_ok(s: &str, what: &str) -> Result<(), String> {
    if s.is_empty() || s.chars().count() > 4000 || s.starts_with("--") || s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(format!("{what}: text of up to 4000 characters that does not start with --"));
    }
    Ok(())
}

/// The command line for a person's action and the input of its form: checked against
/// [`PERSON`]. Returns the command and whether it runs in the compartment's folder.
pub fn person_argv(argv: &[String], fields: &[crate::model::Field], input: &Value) -> Result<(Vec<String>, bool), String> {
    let cmd = PERSON
        .iter()
        .find(|c| argv.len() == c.words.len() + c.ids && argv.iter().zip(c.words.iter()).all(|(a, w)| a == w))
        .ok_or_else(|| format!("the console does not run `cpt {}` for the person", argv.join(" ")))?;
    for id in &argv[cmd.words.len()..] {
        word_ok(id, "an id")?;
    }
    let mut out = argv.to_vec();
    let mut tail = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for f in fields {
        let given: Vec<String> = match &input[&f.name] {
            Value::String(t) if f.multi => t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect(),
            Value::String(t) => Some(t.trim().to_owned()).filter(|t| !t.is_empty()).into_iter().collect(),
            Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect(),
            Value::Null => vec![],
            _ => return Err(format!("{}: text", f.label)),
        };
        if given.is_empty() {
            if f.required {
                return Err(format!("{} is needed", f.label));
            }
            continue;
        }
        for g in &given {
            word_ok(g, &f.label)?;
            if !f.options.is_empty() && !f.options.contains(g) {
                return Err(format!("{}: one of {}", f.label, f.options.join(", ")));
            }
        }
        match &f.flag {
            Some(flag) => {
                let multi = cmd.multi.contains(&flag.as_str());
                if !multi && !cmd.flags.contains(&flag.as_str()) {
                    return Err(format!("`cpt {}` takes no {flag}", cmd.words.join(" ")));
                }
                if !seen.insert(flag.clone()) || (!multi && given.len() > 1) {
                    return Err(format!("{flag} is given once"));
                }
                for g in given {
                    out.push(flag.clone());
                    out.push(g);
                }
            }
            None => tail.push(given.join(" ")),
        }
    }
    if tail.len() > cmd.tail {
        return Err(format!("`cpt {}` takes {} more words", cmd.words.join(" "), cmd.tail));
    }
    out.extend(tail);
    Ok((out, cmd.in_compartment))
}

/// The input a program panel's action is given: only its declared fields, each text (one
/// of its options when it has some), required ones present. Nothing else of the face's.
pub fn program_input(fields: &[crate::model::Field], input: &Value) -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    if let Some(k) = input.as_object().into_iter().flatten().map(|(k, _)| k).find(|k| !fields.iter().any(|f| &f.name == *k)) {
        return Err(format!("{k:?}: not a field of this action"));
    }
    for f in fields {
        if !token_ok(&f.name) {
            return Err(format!("{:?} is not a field name", f.name));
        }
        let v = match &input[&f.name] {
            Value::String(t) if !t.trim().is_empty() => t.trim().to_owned(),
            Value::String(_) | Value::Null if !f.required => continue,
            Value::String(_) | Value::Null => return Err(format!("{} is needed", f.label)),
            _ => return Err(format!("{}: text", f.label)),
        };
        if v.chars().count() > 4000 || v.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            return Err(format!("{}: up to 4000 characters of text", f.label));
        }
        if !f.options.is_empty() && !f.options.contains(&v) {
            return Err(format!("{}: one of {}", f.label, f.options.join(", ")));
        }
        out.insert(f.name.clone(), Value::String(v));
    }
    Ok(Value::Object(out))
}

/// The one kind of rule the console writes: one decision, one compartment, in the shadow. The
/// names are of plain letters, so they need no quoting; whether they exist, cpt says.
fn shadow_rule(decision: &str, compartment: &str) -> Result<String, String> {
    if !cpt_client::name::ok(decision) || !cpt_client::name::ok(compartment) {
        return Err(format!("{decision:?} in {compartment:?}: not a decision and a compartment"));
    }
    Ok(format!("[[rule]]\ndecision = \"{decision}\"\ncompartment = \"{compartment}\"\nmode = \"shadow\"\n"))
}

/// Do `action`. `input`: the answer's word and note, or the reason. `locale`: the console's.
pub fn act(src: &Source, ext: &Extensions, surface: Option<&str>, action: &Action, input: &Value, locale: &str) -> Result<Value, String> {
    match action {
        Action::Program { panel, name, .. } => {
            if !token_ok(panel) || !token_ok(name) {
                return Err(format!("{panel:?} {name:?}: not a panel's action"));
            }
            // The panel as it is now: the action must be one it offers (same name, same
            // fields); the face's copy of it is not trusted.
            let req = json!({ "filter": {}, "options": {}, "locale": locale, "compartment": Value::Null });
            let now = ext.run_panel(src, panel, &req)?;
            let offered = now
                .all_actions()
                .into_iter()
                .find_map(|a| match a {
                    Action::Program { panel: p, name: n, fields, .. } if p == panel && n == name => Some(fields.clone()),
                    _ => None,
                })
                .ok_or_else(|| format!("panel {panel} does not offer {name} now: open it again"))?;
            let given = program_input(&offered, input)?;
            let mut req = req;
            req["action"] = json!({ "name": name, "input": given });
            let after = ext.run_panel(src, panel, &req)?;
            Ok(json!({ "done": name, "message": after.hint, "panel": after }))
        }
        Action::Answer { id, options, text, .. } => {
            let name = surface.filter(|_| ext.surface).ok_or("no surface is registered for the console: questions are answered at the terminal")?;
            if !token_ok(id) {
                return Err(format!("{id:?} is not a question id"));
            }
            let word = input["word"].as_str().unwrap_or_default().trim().to_owned();
            let note = input["note"].as_str().unwrap_or_default().trim().to_owned();
            if !options.is_empty() && !options.contains(&word) {
                return Err(format!("the answer is one of {}", options.join(", ")));
            }
            if *text {
                text_ok(&format!("{word} {note}"), "the answer")?;
            }
            let a = src.client(None).dialog(name).answer(id, &word, &note).map_err(|e| e.to_string())?;
            let status = match a {
                cpt_client::Asked::Answered { .. } => "answered",
                cpt_client::Asked::Closed { .. } => "closed",
                cpt_client::Asked::Queued { .. } => "queued",
            };
            Ok(json!({ "done": format!("{id}: {status}") }))
        }
        Action::Terminal { argv, compartment, .. } => {
            let line = script(src, argv, compartment.as_deref())?;
            open_terminal(ext, &line)?;
            Ok(json!({ "done": "terminal", "command": format!("cpt {}", argv.join(" ")), "script": line }))
        }
        Action::Cpt { argv, .. } => {
            let schema = cpt_ok(argv)?;
            let reason = text_ok(input["reason"].as_str().unwrap_or_default(), "the reason")?;
            let mut args: Vec<&str> = argv.iter().map(String::as_str).collect();
            args.push(&reason);
            let v = src.json(None, &args, schema)?;
            Ok(json!({ "done": format!("cpt {}", argv[..2].join(" ")), "answer": v }))
        }
        Action::Person { argv, compartment, fields, .. } => {
            let (args, in_compartment) = person_argv(argv, fields, input)?;
            let dir = match (in_compartment, compartment.as_deref()) {
                (true, Some(c)) => Some(src.folder(c).ok_or(format!("no compartment {c}"))?),
                (true, None) => return Err(format!("`cpt {}` runs in a compartment's folder: which compartment", argv.join(" "))),
                (false, _) => None,
            };
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            let v = src.person_run(dir, &a)?;
            Ok(json!({ "done": format!("cpt {}", argv.iter().take(2).cloned().collect::<Vec<_>>().join(" ")), "answer": v }))
        }
        Action::Rule { decision, compartment, why, .. } => {
            let rules = shadow_rule(decision, compartment)?;
            let why = text_ok(why, "why")?;
            let v = src.send(&["autonomy", "propose"], &json!({ "rules": rules, "why": why }), "cpt.proposal/1")?;
            let id = v["id"].as_str().ok_or("cpt autonomy propose gave no id")?;
            // The person has just agreed to this very rule: apply it now, as their answer in
            // the queue. Left there, the next one applied would make it stale. cpt checks it
            // as any other; what it does not take stays in the queue, with why.
            Ok(match apply_proposal(src, id) {
                Ok(a) => json!({ "done": id, "applied": true, "answer": a }),
                Err(e) => json!({ "done": id, "applied": false, "why": e, "answer": v }),
            })
        }
        Action::Go { .. } | Action::Open { .. } | Action::Copy { .. } | Action::Review { .. } => Err("go, open, copy and review are done by the face".into()),
    }
}

/// The person's `apply` on proposal `id`, through its question in the queue.
fn apply_proposal(src: &Source, id: &str) -> Result<Value, String> {
    let subject = format!("proposal:{id}");
    let queue = src.json(None, &["queue", "list"], "cpt.queue/1")?;
    let q = crate::panels::items(&queue)
        .into_iter()
        .find(|q| q["subject"] == subject.as_str() && q["state"] == "open")
        .and_then(|q| q["id"].as_str().map(str::to_owned))
        .ok_or_else(|| format!("{id} is not in the queue yet"))?;
    src.person_run(None, &["queue", "answer", &q, "apply"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn only_the_listed_commands() {
        assert!(terminal_ok(&v(&["work", "review", "w1"])).is_ok());
        assert!(terminal_ok(&v(&["decisions", "show", "req-x", "I-0001"])).is_ok());
        assert!(terminal_ok(&v(&[])).is_ok());
        assert!(terminal_ok(&v(&["work", "review", "--json"])).is_err(), "no flags in ids");
        assert!(terminal_ok(&v(&["work", "review", "w1; rm -rf ~"])).is_err());
        assert!(terminal_ok(&v(&["release", "x"])).is_err());
        assert!(terminal_ok(&v(&["work", "review", "w1", "extra"])).is_err());
        assert_eq!(cpt_ok(&v(&["stop", "r1", "--reason"])), Ok("cpt.stop/1"));
        assert!(cpt_ok(&v(&["hold", "all", "--reason"])).is_ok());
        assert!(cpt_ok(&v(&["hold", "all", "--stop", "--reason"])).is_err());
        assert!(cpt_ok(&v(&["queue", "answer", "q1", "yes"])).is_err(), "cpt's own decisions are not answered here");
    }

    #[test]
    fn secrets_are_only_set_up_at_a_terminal_and_no_value_is_taken_here() {
        assert!(terminal_ok(&v(&["secret", "setup", "company-a"])).is_ok());
        for a in [
            &["secret", "setup"][..],
            &["secret", "setup", "company-a", "value"],
            &["secret", "setup", "--help"],
            &["secret", "set", "company-a", "key"],
            &["secret", "remove", "company-a", "key"],
        ] {
            assert!(terminal_ok(&v(a)).is_err(), "{a:?}");
        }
        assert!(person_argv(&v(&["secret", "setup", "company-a"]), &[], &json!({})).is_err(), "never run by the console itself");
        assert!(cpt_ok(&v(&["secret", "setup", "company-a"])).is_err());
    }

    #[test]
    fn a_form_becomes_flags_the_command_takes() {
        use crate::model::Field;
        let f = vec![
            Field::new("value", "Value", "text").flag("--value").required(),
            Field::new("evidence", "Evidence", "textarea").flag("--evidence").multi(),
            Field::new("at", "At", "date").flag("--at").required(),
        ];
        let (a, here) = person_argv(
            &v(&["decisions", "decide", "req", "I-0001"]),
            &f,
            &serde_json::json!({ "value": "CSV", "evidence": "a.pdf\nb.pdf=minutes", "at": "2026-12-07" }),
        )
        .unwrap();
        assert!(here);
        assert_eq!(
            a,
            v(&["decisions", "decide", "req", "I-0001", "--value", "CSV", "--evidence", "a.pdf", "--evidence", "b.pdf=minutes", "--at", "2026-12-07"])
        );
        // Required, not a flag, flags the command does not take, commands not listed.
        assert!(person_argv(&v(&["decisions", "decide", "req", "I-0001"]), &f, &serde_json::json!({ "value": "x" })).is_err());
        assert!(person_argv(&v(&["decisions", "decide", "req", "I-0001"]), &f, &serde_json::json!({ "value": "--by", "at": "x" })).is_err());
        let bad = vec![Field::new("x", "X", "text").flag("--options")];
        assert!(person_argv(&v(&["decisions", "decide", "req", "I-0001"]), &bad, &serde_json::json!({ "x": "{}" })).is_err());
        assert!(person_argv(&v(&["secret", "set", "k"]), &[], &serde_json::json!({})).is_err());
        assert!(person_argv(&v(&["ext", "accept", "--force"]), &[], &serde_json::json!({})).is_err());
        let w = vec![Field::new("word", "Answer", "choice").options(&["yes", "no"]).required(), Field::new("note", "Note", "text")];
        assert_eq!(
            person_argv(&v(&["queue", "answer", "q-1"]), &w, &serde_json::json!({ "word": "yes", "note": "ok" })).unwrap().0,
            v(&["queue", "answer", "q-1", "yes", "ok"])
        );
        assert!(person_argv(&v(&["queue", "answer", "q-1"]), &w, &serde_json::json!({ "word": "maybe" })).is_err());
        let sel = vec![Field::new("selector", "Camera", "choice").options(&["uid:cam0", "label:OBS"]).required()];
        assert_eq!(
            person_argv(&v(&["capture-camera", "select", "ev1"]), &sel, &serde_json::json!({ "selector": "uid:cam0" })).unwrap(),
            (v(&["capture-camera", "select", "ev1", "uid:cam0"]), true)
        );
        let prb = vec![Field::new("device", "Device", "choice").flag("--device").options(&["uid:cam0"]).required()];
        assert_eq!(
            person_argv(&v(&["capture-camera", "probe"]), &prb, &serde_json::json!({ "device": "uid:cam0" })).unwrap(),
            (v(&["capture-camera", "probe", "--device", "uid:cam0"]), true)
        );
        let st = vec![Field::new("minutes", "Minutes", "text").flag("--minutes")];
        assert_eq!(
            person_argv(&v(&["capture-camera", "start", "ev1"]), &st, &serde_json::json!({ "minutes": "15" })).unwrap(),
            (v(&["capture-camera", "start", "ev1", "--minutes", "15"]), true)
        );
        let st_tail = vec![Field::new("event", "Event ID", "text").required(), Field::new("minutes", "Minutes", "text").flag("--minutes")];
        assert_eq!(
            person_argv(&v(&["capture-camera", "start"]), &st_tail, &serde_json::json!({ "event": "ev2", "minutes": "10" })).unwrap(),
            (v(&["capture-camera", "start", "--minutes", "10", "ev2"]), true)
        );
        assert_eq!(
            person_argv(&v(&["capture-camera", "start", "--video"]), &st_tail, &serde_json::json!({ "event": "ev3", "minutes": "5" })).unwrap(),
            (v(&["capture-camera", "start", "--video", "--minutes", "5", "ev3"]), true)
        );
        let st_bad = vec![Field::new("x", "X", "text").flag("--unknown")];
        assert!(person_argv(&v(&["capture-camera", "start"]), &st_bad, &serde_json::json!({ "x": "1" })).is_err());
        for verb in ["capture", "snapshot", "stop", "done"] {
            assert!(person_argv(&v(&["capture-camera", verb, "ev1"]), &[], &serde_json::json!({})).unwrap().1);
        }
    }

    #[test]
    fn the_console_writes_only_a_shadow_rule_for_one_compartment() {
        assert_eq!(shadow_rule("accept", "company-a").unwrap(), "[[rule]]\ndecision = \"accept\"\ncompartment = \"company-a\"\nmode = \"shadow\"\n");
        for (d, c) in [("accept", "*"), ("accept\"\nmode = \"live", "a"), ("accept", "a\"\nmode = \"live\"\n#"), ("", "a")] {
            assert!(shadow_rule(d, c).is_err(), "{d:?} {c:?}");
        }
        // Letting a rule decide is the person's command, by the rule's id and nothing more.
        assert!(person_argv(&v(&["autonomy", "mode", "r-0a1b2c3d4e5f", "live"]), &[], &json!({})).is_ok());
        assert!(person_argv(&v(&["autonomy", "mode", "r-0a1b2c3d4e5f"]), &[], &json!({})).is_err());
        assert!(person_argv(&v(&["mcp", "revoke", "--all"]), &[], &json!({})).is_err(), "one at a time");
    }

    #[test]
    fn the_script_quotes_everything() {
        let src = Source {
            exe: "/opt/c p t/cpt".into(),
            root: "/t".into(),
            compartments: vec![("company-a".into(), "/t/it's a".into())],
            person: None,
            person_until: None,
            refresh: None,
        };
        let s = script(&src, &v(&["work", "review", "w1"]), Some("company-a")).unwrap();
        #[cfg(windows)]
        assert!(s.contains("it''s a"));
        #[cfg(not(windows))]
        assert_eq!(s, "cd '/t/it'\\''s a' && '/opt/c p t/cpt' 'work' 'review' 'w1'");
        assert!(script(&src, &v(&["work", "review", "w1"]), Some("company-z")).is_err());
    }
}
