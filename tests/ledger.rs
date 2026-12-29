//! The decisions ledger: a customer's decision kept with its evidence, overturned later,
//! corrected, folded per issue at any time; sessions only raise and propose; works that
//! rest on a decision learn when it no longer stands.
use cpt::ledger::{self, Actor, Correct, Decide, Policy, View};
use cpt::work::{self, Place};
use cpt::CompartmentId;
use serde_json::json;
use std::fs;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

const PERSON: &str = "person:t";

struct T {
    _t: tree::Tree,
    p: Place,
}

fn tree() -> T {
    let t = tree::Tree::new();
    t.label("company-b", "company-b", "allow = [\"claude\"]\n").label("company-c", "company-c", "allow = [\"claude\"]\n");
    t.write("company-b/inbox/minutes-1120.txt", "minutes: CSV is id,name").write("company-b/inbox/mail-1201.txt", "please add amount");
    t.write("company-c/secret.txt", "c's");
    let (root, dir) = (t.root.clone(), t.root.join("company-b"));
    T { p: Place { compartment: CompartmentId::new("company-b").unwrap(), dir, root }, _t: t }
}

fn customer(id: &str) -> Actor {
    Actor::parse(&format!("customer:{id}"), Some("業務責任者")).unwrap()
}

fn decide(value: &str, by: &str, at: &str, evidence: Vec<ledger::Evidence>, sup: Option<&str>, change: Option<&str>, reason: Option<&str>) -> Decide {
    Decide {
        value: json!(value),
        options: None,
        decided_by: customer(by),
        decided_at: at.into(),
        via: Some("meeting".into()),
        evidence,
        supersedes: sup.map(str::to_owned),
        change: change.map(str::to_owned),
        reason: reason.map(str::to_owned),
    }
}

#[test]
fn a_customer_decision_is_kept_overturned_corrected_and_folded() {
    let t = tree();
    let p = &t.p;
    let pol = Policy { confirm_kinds: vec!["minutes-approved".into()], ..Policy::default() };
    let i = ledger::raise(p, "req-x", "CSV columns", Some("report.csv"), Some("REQ-12"), PERSON, Default::default()).unwrap();
    assert_eq!(i, "I-0001");
    assert!(ledger::raise(p, "req-x", "again", None, Some("REQ-12"), PERSON, Default::default()).is_err(), "one ref, one issue");

    // A session proposes; it may not decide.
    let e = ledger::propose(p, "req-x", &i, json!("id,name"), Some("from the hearing"), "agent:r1", Default::default()).unwrap();
    assert_eq!(e, "E-0002");
    let err = ledger::decide(p, &pol, "req-x", &i, decide("id,name", "acme/suzuki", "2026-11-20", vec![], None, None, None), "agent:r1").unwrap_err();
    assert!(err.contains("person"), "{err}");

    // Said in a meeting: stated. Approved minutes confirm it.
    let (d1, a) = ledger::decide(p, &pol, "req-x", &i, decide("id,name", "acme/suzuki", "2026-11-20T15:00+09:00", vec![], None, None, None), PERSON).unwrap();
    assert_eq!(a, "stated");
    let weak = ledger::evidence(p, &pol, "inbox/minutes-1120.txt").unwrap();
    assert!(ledger::confirm(p, &pol, "req-x", &i, None, "2026-11-22", None, vec![weak], PERSON).is_err(), "a kind the policy does not count");
    let ev = ledger::evidence(p, &pol, "inbox/minutes-1120.txt=minutes-approved").unwrap();
    assert_eq!(ev.path, "inbox/minutes-1120.txt");
    ledger::confirm(p, &pol, "req-x", &i, Some(customer("acme/suzuki")), "2026-11-22", Some("mail"), vec![ev], PERSON).unwrap();

    // A work rests on it.
    let w = work::open(p, "build the CSV export", vec![work::Criterion::Ask("matches the customer?".into())], PERSON).unwrap();
    work::basis(p, &w, &[format!("req-x/{d1}")], PERSON).unwrap();
    assert!(ledger::affected(&p.root, &p.compartment).unwrap().is_empty());

    // Overturned: it must name what it supersedes, say how, and why.
    let mail = ledger::evidence(p, &pol, "inbox/mail-1201.txt=mail").unwrap();
    let err =
        ledger::decide(p, &pol, "req-x", &i, decide("id,name,amount", "acme/sato", "2026-12-01", vec![mail.clone()], None, None, None), PERSON).unwrap_err();
    assert!(err.contains("--supersedes"), "{err}");
    let err = ledger::decide(p, &pol, "req-x", &i, decide("x", "acme/sato", "2026-11-01", vec![], Some(&d1), Some("overturn"), Some("r")), PERSON).unwrap_err();
    assert!(err.contains("correct"), "earlier than what it supersedes: {err}");
    let (d2, a) = ledger::decide(
        p,
        &pol,
        "req-x",
        &i,
        decide("id,name,amount", "acme/sato", "2026-12-01", vec![mail], Some(&d1), Some("overturn"), Some("経理部の追加要望")),
        PERSON,
    )
    .unwrap();
    assert_eq!(a, "stated");
    let hit = ledger::affected(&p.root, &p.compartment).unwrap();
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0]["work"], json!(w));
    assert!(hit[0]["why"].as_str().unwrap().contains(&d2));
    assert!(work::basis(p, &w, &[format!("req-x/{d1}")], PERSON).is_err(), "a work never rests on a superseded decision");

    // The date was recorded wrong: corrected, not decided again.
    ledger::correct(p, &pol, "req-x", &d2, Correct { decided_at: Some("2026-11-30".into()), ..Default::default() }, "typo in the date", PERSON).unwrap();
    assert!(ledger::correct(p, &pol, "req-x", &d2, Correct::default(), "nothing", PERSON).is_err());

    let now = ledger::issues(&p.root, &p.compartment, Some("req-x"), View::default()).unwrap();
    let cur = now[0].current.as_ref().unwrap();
    assert_eq!((cur.event.as_str(), cur.value.clone(), cur.decided_at.as_str()), (d2.as_str(), json!("id,name,amount"), "2026-11-30"));
    assert_eq!(cur.decided_by.id, "acme/sato");
    assert_eq!(cur.recorded_by, PERSON);
    assert_eq!(now[0].changes, 1);
    assert_eq!(now[0].reference.as_deref(), Some("REQ-12"));
    let first = now[0].history.iter().find(|h| h["id"] == d1.as_str()).unwrap();
    assert_eq!(first["superseded_by"], json!(d2));

    // What stood on 11-25 in the world: the first decision, confirmed.
    let then = ledger::issues(&p.root, &p.compartment, Some("req-x"), View { as_of: cpt::clock::parse("2026-11-25"), known_at: None }).unwrap();
    let d = then[0].current.as_ref().unwrap();
    assert_eq!((d.event.as_str(), d.assurance.as_str()), (d1.as_str(), "confirmed"));
    assert_eq!(d.confirmed_by.len(), 1);

    // Reopened, then withdrawn.
    ledger::reopen_or_withdraw(p, "req-x", &i, "reopened", "2026-12-02", "the customer asks again", PERSON).unwrap();
    assert_eq!(ledger::issues(&p.root, &p.compartment, None, View::default()).unwrap()[0].state, "reopened");
    assert!(ledger::propose(p, "req-x", &i, json!("y"), None, "agent:r1", Default::default()).is_ok());
    ledger::reopen_or_withdraw(p, "req-x", &i, "withdrawn", "2026-12-03", "out of scope", PERSON).unwrap();
    assert!(ledger::propose(p, "req-x", &i, json!("z"), None, "agent:r1", Default::default()).is_err());

    // Every event is a line of the chained log.
    let n = cpt::audit::read(&p.root, None, None).unwrap().iter().filter(|l| l["access"] == "ledger").count();
    assert_eq!(n, ledger::lines(&p.root, &p.compartment, Some("req-x")).unwrap().len());
    cpt::audit::verify(&p.root).unwrap();
}

#[test]
fn evidence_stays_in_the_compartment_and_its_tags_come_along() {
    let t = tree();
    let p = &t.p;
    let pol = Policy { oral: false, ..Policy::default() };
    assert!(ledger::evidence(p, &pol, "../company-c/secret.txt").is_err());
    assert!(ledger::evidence(p, &pol, "inbox/none.txt").is_err());
    let i = ledger::raise(p, "nda", "term", None, None, PERSON, Default::default()).unwrap();
    let err = ledger::decide(p, &pol, "nda", &i, decide("3y", "acme/suzuki", "2026-11-20", vec![], None, None, None), PERSON).unwrap_err();
    assert!(err.contains("oral = false"), "{err}");

    // A file that came in from company-c under an agreement carries it.
    let f = p.dir.join("inbox/minutes-1120.txt");
    cpt::audit::append(
        &p.root,
        &json!({ "tool": "Write", "access": "write", "allowed": true, "path": f,
        "derived_from": [{ "agreement": "nda-bc", "owner": "company-c" }] }),
    )
    .unwrap();
    let ev = ledger::evidence(p, &pol, "inbox/minutes-1120.txt=minutes").unwrap();
    assert_eq!(ev.carries.len(), 1);
    let (_, a) = ledger::decide(p, &pol, "nda", &i, decide("3y", "acme/suzuki", "2026-11-20", vec![ev], None, None, None), PERSON).unwrap();
    assert_eq!(a, "confirmed", "no confirm_kinds: any evidence confirms");
    let (digest, carries) = ledger::digest(&p.root, &p.compartment).unwrap().unwrap();
    assert!(digest.contains("nda/I-0001 term"), "{digest}");
    assert_eq!(carries.iter().next().unwrap().owner.as_str(), "company-c");
    // A session that is told takes it in.
    ledger::note_read(&p.root, &p.compartment, Some("r9"), "cpt mcp", &carries).unwrap();
    assert_eq!(cpt::origin::of_session(&p.root, "r9").unwrap(), carries);
    // Another compartment sees none of it.
    assert!(ledger::issues(&p.root, &CompartmentId::new("company-c").unwrap(), None, View::default()).unwrap().is_empty());
}

#[test]
fn a_session_lists_and_proposes_but_never_decides_from_the_shell() {
    let t = tree();
    let run = |args: &[&str], session: bool| {
        let mut cmd = tree::cpt();
        cmd.args(args).current_dir(&t.p.dir).stdin(Stdio::null()).env("HOME", t.p.root.parent().unwrap());
        if session {
            cmd.env("CPT_SESSION", "company-b");
        }
        let o = cmd.output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let (ok, out, err) = run(&["decisions", "raise", "req", "--title", "delivery date"], true);
    assert!(ok, "{err}");
    assert!(out.contains("I-0001"), "{out}");
    let (ok, _, err) = run(&["decisions", "propose", "req", "I-0001", "--value", "{\"date\":\"2027-03-31\"}", "--reason", "hearing"], true);
    assert!(ok, "{err}");
    let (ok, _, err) = run(&["decisions", "decide", "req", "I-0001", "--value", "x", "--by", "customer:acme/a", "--at", "2026-11-20"], true);
    assert!(!ok);
    assert!(err.contains("person"), "{err}");
    let (ok, out, err) = run(&["decisions", "list"], false);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["schema"], "cpt.decisions/1");
    assert_eq!(v["items"][0]["state"], "proposed");
    let (ok, _, err) = run(&["decisions", "list", "--bogus", "x"], false);
    assert!(!ok && err.contains("--bogus"), "{err}");
}

#[test]
fn the_policy_is_an_operator_file_and_every_record_names_it() {
    let t = tree();
    let p = &t.p;
    let config = p.root.parent().unwrap().join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("ledger.toml"), "confirm_kinds = [\"signed\"]\n[compartment.company-b]\noral = false\n").unwrap();
    assert!(cpt::ext::fingerprint(&config).contains_key("ledger.toml"), "governed: a change waits for cpt ext accept");
    let pol = ledger::policy(Some(&config), &p.compartment).unwrap();
    assert!(!pol.oral);
    assert_eq!(pol.confirm_kinds, vec!["signed".to_owned()]);
    let other = ledger::policy(Some(&config), &CompartmentId::new("company-c").unwrap()).unwrap();
    assert!(other.oral, "the compartment section applies to its compartment only");
    let i = ledger::raise(p, "c", "price", None, None, PERSON, Default::default()).unwrap();
    let ev = ledger::evidence(p, &pol, "inbox/mail-1201.txt=signed").unwrap();
    ledger::decide(p, &pol, "c", &i, decide("100", "acme/a", "2026-12-01", vec![ev], None, None, None), PERSON).unwrap();
    let line = ledger::lines(&p.root, &p.compartment, Some("c")).unwrap().pop().unwrap();
    assert_eq!(line["policy_sha256"].as_str(), pol.sha256.as_deref());
    assert_eq!(line["assurance"], "confirmed");
    fs::write(config.join("ledger.toml"), "kinds = [\"x\"]\n[bogus]\n").unwrap();
    assert!(ledger::policy(Some(&config), &p.compartment).is_err(), "unknown keys are refused");
}

/// A session's question may decide an issue: the person is shown that first, only the person
/// answers it (at the terminal), and the answer is recorded as the issue's decision, replacing
/// the one shown. Any other answer decides nothing. The running session is told the answer
/// and what came of it once, with the next call that goes through.
#[test]
fn a_question_that_decides_an_issue_is_the_persons_and_its_answer_is_recorded_as_the_decision() {
    let t = tree();
    let (p, tr) = (&t.p, &t._t);
    let i = ledger::raise(p, "req", "delivery date", None, None, PERSON, Default::default()).unwrap();
    let server = cpt::mcp::Server {
        session: Some(p.compartment.clone()),
        run: Some("r-ask".into()),
        cwd: p.dir.clone(),
        config_dir: Some(tr.config.clone()),
        state_dir: tr.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |name: &str, args: serde_json::Value| tree::mcp_call(&server, name, args);
    let (ok, out) = call("ask_person", json!({ "question": "Which delivery date?", "decides": "req/I-0099" }));
    assert!(!ok && out.contains("no issue I-0099"), "{out}");
    let (ok, out) = call("ask_person", json!({ "question": "Which delivery date?", "decides": format!("req/{i}") }));
    assert!(ok && out.contains("asked as q1") && out.contains("only the person answers it"), "{out}");
    // Wherever it is shown, it starts with what the answer does; no rule and no channel answers it.
    let q = cpt::queue::get(&tr.state, "q1").unwrap();
    let title = q.title.own().expect("the session read no other compartment");
    assert!(title.starts_with("[Your answer is recorded as the decision of req/I-0001 (delivery date)"), "{title}");
    assert!(title.contains("no decision stands yet") && title.ends_with("Which delivery date?"), "{title}");
    assert!(q.person_only && !q.answer_candidate());
    let refused = cpt::queue::answer(&p.root, &tr.state, &tr.config, "q1", "", "2027-03-31", PERSON, "company-b/ops", 1).unwrap_err();
    assert!(refused.message.contains("the person's to answer"), "{refused}");
    let now = cpt::clock::now_unix();
    let v = cpt::queue::answer(&p.root, &tr.state, &tr.config, "q1", "2027-03-31", "", PERSON, "terminal", now).unwrap();
    assert_eq!(v["done"]["decision"], "recorded as decision E-0002 of req/I-0001", "{v}");
    let current = || ledger::issues(&p.root, &p.compartment, Some("req"), View::default()).unwrap().remove(0).current.unwrap();
    let d = current();
    assert_eq!((d.event.as_str(), d.value.clone(), d.decided_by.to_string()), ("E-0002", json!("2027-03-31"), PERSON.to_owned()));
    // A call that fails tells its error alone; the next that goes through tells the answer, once.
    let (ok, out) = call("work_show", json!({ "id": "w9" }));
    assert!(!ok && !out.contains("2027-03-31"), "{out}");
    let (ok, out) = call("work_list", json!({}));
    assert!(
        ok && out.contains("q1 (person:t, ") && out.contains(", operator):") && out.contains("2027-03-31 (recorded as decision E-0002 of req/I-0001)"),
        "{out}"
    );
    assert!(!call("work_list", json!({})).1.contains("q1"), "told once");
    // The next question shows the decision it would replace; an answer that is not the
    // person's at the terminal is kept, decides nothing, and the session is told so.
    let (ok, out) = call("ask_person", json!({ "question": "Still the 31st?", "decides": format!("req/{i}") }));
    assert!(ok, "{out}");
    let q = cpt::queue::get(&tr.state, "q2").unwrap();
    assert!(q.title.own().is_some_and(|t| t.contains("replaces the decision that stands (E-0002)")), "{q:?}");
    let v = cpt::queue::answer(&p.root, &tr.state, &tr.config, "q2", "", "2027-04-30", "policy:r-x", "terminal", now).unwrap();
    assert!(v["done"]["decision"].as_str().unwrap().contains("was not decided: only the person decides it"), "{v}");
    assert_eq!(current().event, "E-0002", "nothing was recorded");
    let answers = call("ask_answers", json!({})).1;
    assert_eq!(serde_json::from_str::<serde_json::Value>(&answers).unwrap()[1]["answer_source"], "unknown");
    assert!(answers.contains("2027-04-30 (req/I-0001 was not decided"), "{answers}");
}

/// A deciding question's answer is saved before the ledger is written, and what came of it
/// after. A session that calls in between is not told the answer yet: told then, it would be
/// told without whether its issue was decided, and never again.
#[test]
fn a_session_is_told_a_deciding_answer_only_with_whether_it_decided() {
    let t = tree();
    let (p, tr) = (&t.p, &t._t);
    let i = ledger::raise(p, "req", "delivery date", None, None, PERSON, Default::default()).unwrap();
    let server = cpt::mcp::Server {
        session: Some(p.compartment.clone()),
        run: Some("r-gap".into()),
        cwd: p.dir.clone(),
        config_dir: Some(tr.config.clone()),
        state_dir: tr.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |name: &str, args: serde_json::Value| tree::mcp_call(&server, name, args);
    assert!(call("ask_person", json!({ "question": "Which delivery date?", "decides": format!("req/{i}") })).0);
    // The queue as it is between the two writes: answered, nothing known of the decision yet.
    let path = tr.state.join("queue").join("queue.json");
    let mut queue: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    queue["questions"][0]["state"] = json!("answered");
    queue["questions"][0]["answer"] = json!({ "word": "", "note": "2027-03-31", "by": PERSON, "via": "terminal", "at": 1 });
    fs::write(&path, serde_json::to_vec(&queue).unwrap()).unwrap();
    let (ok, out) = call("work_list", json!({}));
    assert!(ok && !out.contains("2027-03-31"), "{out}");
    let answers = call("ask_answers", json!({})).1;
    assert!(!answers.contains("2027-03-31"), "{answers}");
    assert!(serde_json::from_str::<serde_json::Value>(&answers).unwrap()[0]["answer_source"].is_null());
    // Once what came of it is saved, it is told, with it, once.
    queue["questions"][0]["decides"]["not_decided"] = json!("the ledger refused it");
    fs::write(&path, serde_json::to_vec(&queue).unwrap()).unwrap();
    let out = call("work_list", json!({})).1;
    assert!(out.contains("2027-03-31 (req/I-0001 was not decided: the ledger refused it)"), "{out}");
    assert!(!call("work_list", json!({})).1.contains("2027-03-31"), "told once");
}

/// What a person records (decided, ...) a program records by a `decisions` rule naming the
/// event, in the rule's name; a session never does.
#[test]
fn a_decisions_rule_records_only_the_events_it_names() {
    let t = tree();
    let base = t.p.root.parent().unwrap().to_path_buf();
    let (config, state) = (base.join("rule-config"), base.join("rule-state"));
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&state).unwrap();
    let run = |args: &[&str], session: bool| {
        let mut cmd = tree::cpt();
        cmd.args(args).current_dir(&t.p.dir).stdin(Stdio::null()).env("CPT_CONFIG_DIR", &config).env("CPT_STATE_DIR", &state);
        if session {
            cmd.env("CPT_SESSION", "company-b");
        }
        let o = cmd.output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let policy = |what: &str| {
        fs::write(
            config.join("autonomy.toml"),
            format!("owner = \"P\"\n[[rule]]\ndecision = \"decisions\"\ncompartment = \"company-b\"\nwhat = [\"{what}\"]\nmode = \"live\"\n"),
        )
        .unwrap()
    };
    assert!(run(&["decisions", "raise", "req", "--title", "delivery date"], false).0);
    let decide = ["decisions", "decide", "req", "I-0001", "--value", "\"2027-03-31\"", "--by", "customer:acme/a", "--at", "2026-11-20"];
    let (ok, _, err) = run(&decide, false);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    policy("confirmed");
    let (ok, _, err) = run(&decide, false);
    assert!(!ok && err.contains("no rule delegates it"), "a rule for confirmed does not decide: {err}");
    policy("decided");
    let (ok, _, err) = run(&decide, true);
    assert!(!ok && err.contains("session"), "{err}");
    let (ok, _, err) = run(&decide, false);
    assert!(ok, "{err}");
    let line = ledger::lines(&t.p.root, &t.p.compartment, Some("req")).unwrap().pop().unwrap();
    assert!(line["by"].as_str().unwrap().starts_with("policy:r-"), "{line}");
    assert_eq!(line["event"], "decided");
}

/// A decisions line in the chained log whose origin a reader cannot take in.
fn append_proposal(p: &Place, id: &str, carries: serde_json::Value) {
    cpt::audit::append(
        &p.root,
        &json!({ "tool": "cpt decisions", "access": "ledger", "allowed": true, "compartment": p.compartment,
            "case": "req-x", "issue": "I-0001", "event": "proposed", "id": id, "by": "agent:r1", "value": "v", "carries": carries }),
    )
    .unwrap();
}

#[test]
fn a_malformed_origin_in_the_log_stops_the_case_and_says_how_to_fix_it() {
    // A line in the chained log whose owner does not read: the case is refused (to read and
    // to record), rather than read without what the line carries.
    let t = tree();
    let p = &t.p;
    ledger::raise(p, "req-x", "CSV columns", None, None, PERSON, Default::default()).unwrap();
    ledger::raise(p, "other", "kept apart", None, None, PERSON, Default::default()).unwrap();
    append_proposal(p, "E-0002", json!([{ "agreement": "nda-bc", "owner": "../company-c" }]));
    cpt::audit::verify(&p.root).unwrap();
    let err = ledger::issues(&p.root, &p.compartment, Some("req-x"), View::default()).unwrap_err();
    for part in ["'company-b'", "case req-x", "issue I-0001", "event E-0002", "`carries` is malformed", "cpt audit verify", "cpt audit restore"] {
        assert!(err.contains(part), "{part}: {err}");
    }
    assert!(ledger::issues(&p.root, &p.compartment, None, View::default()).is_err(), "the compartment's list folds every case");
    assert!(ledger::propose(p, "req-x", "I-0001", json!("w"), None, "agent:r1", Default::default()).is_err(), "nothing is recorded on it");
    assert!(ledger::digest(&p.root, &p.compartment).is_err());
    // Another case of the compartment still reads.
    assert_eq!(ledger::issues(&p.root, &p.compartment, Some("other"), View::default()).unwrap().len(), 1);
}
