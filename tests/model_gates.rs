//! What the models say of cpt's gates, asked of the code: each row a model gives (`--vectors`) is
//! done with the real policy file, queue, filters and knowledge, and must come out the same.
//! A model alone shows that what was written down holds; this shows that it is what cpt does.
#![cfg(unix)]
use cpt::autonomy::{self, Considered};
use cpt::queue;
use serde::de::DeserializeOwned;
use std::process::Command;
#[path = "support/tree.rs"]
mod tree;

const NOW: i64 = 1_765_368_000;
const RULE: &str = "policy:r-test (owner P)";

fn vectors<T: DeserializeOwned>(model: &str) -> T {
    let out = Command::new("python3").args(["-B", &format!("docs/formal/{model}"), "--vectors"]).output().unwrap();
    assert!(out.status.success(), "{model}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Every row that comes out otherwise, together: one wrong gate is seen whole.
fn same(wrong: Vec<String>, rows: usize) {
    assert!(wrong.is_empty(), "{} of {rows} rows differ from the model:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two gates one after the other: a filter rule lets content through (or not), and then a rule,
/// or the person, makes it common knowledge.
#[test]
fn what_a_filter_rule_lets_through_and_who_then_promotes_it_is_as_the_model_says() {
    tree::no_own_config("model-gates");
    type Row = (String, Vec<String>, bool, bool, bool);
    let rows: Vec<Row> = vectors("boundaries/filter_rule_pass.py");
    assert_eq!(rows.len(), 80);
    let b = cpt::CompartmentId::new("b").unwrap();
    let mut wrong = Vec::new();
    for (text, what, passes, by_rule, by_person) in &rows {
        let t = tree::Tree::new();
        t.labels(&[("b", ""), ("common", "")]);
        t.write("b/knowledge/note.md", text);
        if !what.is_empty() {
            tree::write(&t.config, "autonomy.toml", &format!("owner = \"P\"\n[[rule]]\ndecision = \"filter\"\nwhat = {what:?}\nmode = \"live\"\n"));
        }
        let policy = autonomy::load(&t.config).unwrap();
        cpt::filter::check(&t.root, &t.config, &t.state, &b, "promote", text.as_bytes(), serde_json::json!({})).unwrap();
        // As `cpt filter pass` does for a program (src/cli/matters.rs).
        let sha = cpt::audit::sha256_hex(text.as_bytes());
        let (flags, to_name) = cpt::filter::waiting_kinds(&cpt::store::tree_identity(&t.root).unwrap(), &t.state, &b, &sha);
        let ask = autonomy::Ask { decision: "filter", compartment: "b", subject: &sha, what: "pass", flags, to_name: to_name.clone(), ..Default::default() };
        let passed = matches!(autonomy::consider(&t.state, &policy, &ask, NOW).unwrap(), Considered::Rule(_))
            && cpt::filter::pass_by_rule(&t.root, &t.state, &b, &sha, RULE, "read", &to_name).is_ok();
        let promoted = |name: &str, by: &str| cpt::knowledge::promote(&t.root, &t.state, &t.config, &b, "note.md", Some(name), by).is_ok();
        let did = (passed, promoted("by-rule.md", RULE), promoted("by-person.md", "person:test"));
        if did != (*passes, *by_rule, *by_person) {
            wrong.push(format!("{text:?} with {what:?}: model {:?}, cpt {did:?} (passed, a rule promotes, the person does)", (passes, by_rule, by_person)));
        }
    }
    same(wrong, rows.len());
}

/// Every operation only a rule naming it takes: the code's list is the model's, and each form of
/// an entry takes what the model says.
#[test]
fn the_operations_a_rule_must_name_are_the_models() {
    #[derive(serde::Deserialize)]
    struct Named {
        named: Vec<(String, String)>,
        rows: Vec<(String, Option<String>, String, bool)>,
    }
    let v: Named = vectors("autonomy/named_operations.py");
    let code: Vec<(String, String)> = autonomy::OPT_IN.iter().map(|(d, w)| ((*d).into(), (*w).into())).collect();
    assert_eq!(code, v.named, "an operation added to or dropped from OPT_IN is decided in docs/formal/autonomy/named_operations.py too");
    let wrong = v.rows.iter().filter(|(d, entry, op, taken)| autonomy::names_operation(d, entry.as_deref(), op) != *taken);
    same(wrong.map(|row| format!("{row:?}")).collect(), v.rows.len());
}

/// An extension's question before its key is asked, and the key's answer to one that is.
#[test]
fn which_questions_a_rule_answers_is_as_the_model_says() {
    type Row = (String, String, bool, bool, bool, bool, bool, bool, bool, bool, bool);
    let rows: Vec<Row> = vectors("autonomy/a15_dialog_answer.py");
    assert_eq!(rows.len(), 1920);
    let t = tree::Tree::new();
    let role = "llms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\n";
    t.label("b", "b", &format!("allow = [\"claude\"]\n[role.checker]\n{role}"));
    for ext in ["notes", "unaccepted"] {
        tree::write(&t.config, &format!("ext/{ext}.toml"), "[cpt]\nscopes = [\"b\"]\n");
        if ext == "notes" {
            cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
        }
    }
    let notes = cpt::store::registered(&t.config, "notes").unwrap();
    let put = |kind: &str| {
        let options = if kind == "choose" { vec!["yes", "later"] } else { vec![] };
        let request = serde_json::json!({ "schema": "cpt.dialog/1", "op": "ask", "ext": "notes", "scope": "b", "kind": kind, "options": options, "prompt": "Which one?" });
        let id = cpt::dialog::put(&t.root, &t.state, &notes, &serde_json::from_value(request).unwrap(), 100).unwrap().id;
        queue::get(&t.state, &id).unwrap()
    };
    let questions: std::collections::BTreeMap<&str, queue::Question> = ["text", "confirm", "choose"].map(|k| (k, put(k))).into();
    let mut wrong = Vec::new();
    for policy in rows.chunk_by(|a, b| a.0 == b.0) {
        for live in [false, true] {
            for accepted in [false, true] {
                // The extension the question is from, and the rule's: the same but for "other".
                let ext = if accepted { "notes" } else { "unaccepted" };
                let (source, what) = match policy[0].0.as_str() {
                    "generic" => (None, None),
                    "other" => (Some("other"), None),
                    "exact" => (Some(ext), None),
                    "exact-choice" => (Some(ext), Some("choice")),
                    "exact-reserved" => (Some(ext), Some("reserved")),
                    other => panic!("{other}: a rule this test does not know"),
                };
                let mut rule = "owner = \"P\"\n[[rule]]\ndecision = \"answer\"\ncompartment = \"b\"\nkeys = [\"checker\"]\n".to_owned();
                rule.extend(source.map(|s| format!("source = \"b/ext:{s}\"\n")));
                rule.extend(what.map(|w| format!("what = [\"{w}\"]\n")));
                tree::write(&t.config, "autonomy.toml", &format!("{rule}mode = \"{}\"\n", if live { "live" } else { "shadow" }));
                let mut batch = queue::AnswerBatch::load(&t.root, &t.state, &t.config).unwrap();
                for row in policy.iter().filter(|r| (r.6, r.7) == (accepted, live)) {
                    let (_, kind, here, personal, decides, carries, _, _, option, asked, delivered) = row;
                    let mut q = questions[kind.as_str()].clone();
                    q.from = format!("ext:{ext}");
                    (q.person_only, q.carries) = (*personal, *carries);
                    q.decides = decides.then(|| serde_json::from_value(serde_json::json!({ "case": "c", "issue": "i" })).unwrap());
                    if !here {
                        q.tree = Some("another".into());
                    }
                    // A rule in the shadow asks its key only for a choice (src/cli/decide.rs).
                    let asks = batch.plan(&q, 200).is_ok() && (live || q.requires_choice());
                    let word = if *option { "yes" } else { "neither" };
                    let gives = asks && live && q.answer_gate(word, "", "rule:checker").is_ok();
                    if (asks, gives) != (*asked, *delivered) {
                        wrong.push(format!("{row:?}: cpt asks {asks}, takes the answer {gives}"));
                    }
                }
            }
        }
    }
    same(wrong, rows.len());
}

/// Whether a live rule about rules is asked of proposed rules, and may put them in effect once it
/// answered: every frame, proposer, rule there already and word said of the same before.
#[test]
fn which_proposed_rules_a_rule_puts_in_effect_is_as_the_model_says() {
    type Row = (String, String, String, String, String, String, bool, bool);
    let rows: Vec<Row> = vectors("boundaries/rule_frame_for_a_time.py");
    assert_eq!(rows.len(), 960);
    let a = cpt::CompartmentId::new("a").unwrap();
    let act = |tools: &str, daily: u32, more: &str| format!("[[rule]]\ndecision = \"act\"\ncompartment = \"a\"\ntools = [{tools}]\ndaily = {daily}\n{more}");
    let live = "mode = \"live\"\n";
    let (ahead, past) = (format!("{live}until = \"2099-01-01\"\n"), format!("{live}until = \"2020-01-01\"\n"));
    let now = cpt::clock::now_unix();
    let one = |row: &Row| -> Option<String> {
        let (frame, by, mode, there, said, rule, asked, put) = row;
        let t = tree::Tree::new();
        let (root, config, state) = (&t.root, &t.config, &t.state);
        t.labels(&[("a", "")]);
        let about = if rule == "shadow" { "shadow" } else { "live" };
        let base = format!(
            "owner = \"t\"\n[[rule]]\ndecision = \"rule\"\ncompartment = \"a\"\nwhat = [\"frame-add\"]\nmode = \"{about}\"\nkeys = [\"k\"]\nkeys_in = \"b\"\nuntil_max_days = 7\n"
        );
        let policy = |more: &str| tree::write(config, "autonomy.toml", &format!("{base}{more}"));
        policy(if said == "taken away" { act("\"post\"", 3, live) } else { String::new() }.as_str());
        if frame != "none" {
            let daily = if frame == "holds less" { 1 } else { 10 };
            tree::write(config, &cpt::frame::rules::relative("a"), &act("\"post\", \"read\"", daily, live));
            if frame != "not accepted" {
                cpt::ext::accept(Some(root), config, state, "person:t").unwrap();
            }
        }
        policy(&match there.as_str() {
            "nothing" => String::new(),
            "for a time" => act("\"post\"", 4, &ahead),
            "for a time and over" => act("\"post\"", 4, &past),
            "for a time, for something else" => act("\"read\"", 4, &ahead),
            "in the shadow" => act("\"post\"", 4, ""),
            other => panic!("{other}"),
        });
        let propose = |daily: u32, mode: &str, by: &str| {
            let rules = act("\"post\"", daily, &format!("mode = \"{mode}\"\n"));
            cpt::proposal::propose_policy(root, config, state, &a, &rules, "x", by, now).unwrap()
        };
        match said.as_str() {
            "rejected" => drop(cpt::proposal::decide(root, state, config, &propose(2, "live", "program").id, "reject", "person:t", &|_| true).unwrap()),
            "a key said no" => {
                let no = cpt::act::KeyNo { key: "k".into(), rule: "r".into(), text: "no".into() };
                cpt::proposal::key_no(root, state, &propose(2, "live", "program").id, &no).unwrap();
            }
            _ => {}
        }
        if rule == "held" {
            autonomy::hold(root, state, "decision:rule", "look first", "person:t").unwrap();
        }
        let p = propose(3, mode, by);
        let (loaded, subject) = (autonomy::load(config).unwrap(), cpt::proposal::rules_subject(&p.id));
        let ask =
            autonomy::Ask { decision: "rule", compartment: "a", subject: &subject, what: autonomy::FRAME_ADD, actor: Some("program"), ..Default::default() };
        let takes = matches!(autonomy::consider(state, &loaded, &ask, now).unwrap(), Considered::Rule(r) if r.mode == autonomy::Mode::Live);
        let did = (
            takes && cpt::proposal::additions(root, config, state).unwrap().iter().any(|x| x.id == p.id),
            cpt::proposal::apply_rules(root, config, state, &p, RULE, now + 86_400, now).is_ok(),
        );
        (did != (*asked, *put)).then(|| format!("{row:?}: cpt {did:?}"))
    };
    let wrong = std::thread::scope(|s| {
        let parts: Vec<_> = rows.chunks(rows.len().div_ceil(4)).map(|part| s.spawn(|| part.iter().filter_map(&one).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });
    same(wrong, rows.len());
}
