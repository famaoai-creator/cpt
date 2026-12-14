//! The classifier says, beside the compartment, what an item asks of whom. An action of the
//! person's own comes to their queue; one of someone named or of the organisation is kept to
//! follow up; info and noise are kept as a list. (A file of its own: CPT_CONFIG_DIR is set.)
use cpt::classify;
use cpt::handoff::Agent;
use cpt::intake::{self, Compartment, Ctx, Reader, Source};
use cpt::triage::{self, Filter};
use cpt::work::Handed;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

struct Mail;
impl Reader for Mail {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Ok(json!({ "messages": [
            { "id": "1", "subject": "please approve the plan" },
            { "id": "2", "subject": "the vendor contract, for legal" },
            { "id": "3", "subject": "newsletter" },
        ] }))
    }
}

struct Sorter;
impl Agent for Sorter {
    fn ask(&self, dir: &Path, _role: &str, _resume: Option<&str>, task: &str, _ext: &str) -> Handed {
        assert!(task.contains("KIND: action | info | noise") && task.contains("WHO: me"), "{task}");
        // Read the item the task names, as the agent would.
        let path = task.split(": ").nth(1).and_then(|x| x.split(" (read it)").next()).unwrap();
        let body = fs::read_to_string(dir.join(path)).unwrap();
        let answer = if body.contains("approve") {
            "company-c: a plan to approve\nKIND: action\nWHO: me\nTODO: 計画を承認する\nDUE: 2026-12-10"
        } else if body.contains("contract") {
            "company-c: a contract\nKIND: action\nWHO: 法務部\nTODO: 契約書を確認する\nDUE: none"
        } else {
            "NONE: a newsletter\nKIND: noise"
        };
        Handed { llm: "codex".into(), run: Some("run-sorter".into()), answer: answer.into(), ..Default::default() }
    }
}

#[test]
fn only_an_action_of_the_persons_own_comes_to_their_queue_and_others_are_kept_to_follow_up() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (root, state, config) = (base.join("tree"), base.join("state"), base.join("config"));
    let label = |c: &str, rest: &str| {
        fs::create_dir_all(root.join(c)).unwrap();
        fs::write(root.join(c).join(".label.toml"), format!("compartment = \"{c}\"\n{rest}")).unwrap();
    };
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    label("self", "personal = true\nallow = [\"codex\", \"chatgpt:gmail\"]\n[role.sorter]\nllms = [\"codex\"]\nwrite = []\nshell = false\nconnections = []\n[intake.mail]\nkind = \"pull\"\nfrom = \"chatgpt:gmail\"\ntool = \"search_emails\"\nitems = \"/messages\"\nid = \"/id\"\nfirst = \"emit\"\nclassify = \"sorter\"\n");
    label("company-c", "[intake.from-me]\nkind = \"routed\"\nfrom = \"self/mail\"\nabout = \"C: plans and contracts\"\nclassified = \"auto\"\n");
    std::env::set_var("CPT_CONFIG_DIR", &config);
    intake::poll(&Ctx { root: &root, state: &state, now: 1000, force: true }, None, &Mail).unwrap();
    let out = classify::run(&root, &state, &Sorter, "program", 1000, &|_, _| None).unwrap();
    assert_eq!(out.iter().filter(|x| x.outcome == "sent").count(), 2, "{out:?}");

    // A list must leave the persisted representation untouched, including whitespace.
    let snapshot = state.join("intake/company-c/triage.json");
    let mut data = fs::read(&snapshot).unwrap();
    data.extend_from_slice(b"  ");
    fs::write(&snapshot, &data).unwrap();

    // Mine: one, with what and by when, and a note in the queue under company-c.
    let mine = triage::list(&root, &state, None, Filter::Mine).unwrap();
    assert_eq!(fs::read(&snapshot).unwrap(), data);
    assert_eq!(mine.len(), 1, "{mine:?}");
    assert_eq!(
        (mine[0]["compartment"].as_str(), mine[0]["todo"].as_str(), mine[0]["due"].as_str()),
        (Some("company-c"), Some("計画を承認する"), Some("2026-12-10"))
    );
    let qs = cpt::queue::sync(&root, &state, 1001).unwrap();
    let notes: Vec<_> = qs.iter().filter(|q| q.decision == "inform" && q.state == cpt::queue::State::Open).collect();
    assert_eq!(notes.len(), 1);
    let title = notes[0].title.own().unwrap_or_default();
    assert!(title.contains("計画を承認する") && title.contains("due 2026-12-10") && notes[0].compartment.as_str() == "company-c", "{:?}", notes[0]);
    // Someone else's: kept to follow up, not in the person's queue.
    let others = triage::list(&root, &state, None, Filter::Others).unwrap();
    assert_eq!((others.len(), others[0]["who"].as_str()), (1, Some("法務部")));
    // The newsletter stays in self, as noise.
    let all = triage::list(&root, &state, None, Filter::All).unwrap();
    assert!(all.iter().any(|x| x["compartment"] == "self" && x["kind"] == "noise"), "{all:?}");
    // The log keeps whose and what kind, not the words or the names.
    let log = serde_json::to_string(&cpt::audit::read(&root, None, None).unwrap()).unwrap();
    assert!(log.contains("\"who\":\"me\"") && log.contains("\"who\":\"person\"") && !log.contains("法務部") && !log.contains("承認"), "{log}");

    // Done: it leaves the list and the queue.
    triage::done(&root, &state, mine[0]["item"].as_str().unwrap(), "person:me", 1002).unwrap();
    assert!(triage::list(&root, &state, None, Filter::Mine).unwrap().is_empty());
    let qs = cpt::queue::sync(&root, &state, 1003).unwrap();
    assert!(!qs.iter().any(|q| q.decision == "inform" && q.state == cpt::queue::State::Open));

    let company = cpt::label::CompartmentId::new("company-c").unwrap();
    for (item, at) in [("later", 100), ("earlier", 99)] {
        let t = triage::parse("KIND: action\nWHO: org\nDUE: 2026-12-10").unwrap();
        triage::record(&root, &state, &company, &format!("company-c/from-me/{item}"), item, "self/mail", &t, at).unwrap();
    }
    let rows = triage::list(&root, &state, Some(&company), Filter::Others).unwrap();
    assert_eq!(rows[0]["item"], "company-c/from-me/earlier");
    assert_eq!(rows[1]["item"], "company-c/from-me/later");
    assert!(rows[2]["due"].is_null());
}

#[test]
fn impossible_or_embedded_dates_do_not_become_deadlines() {
    for bad in ["2026-02-29", "2100-02-29", "2026-04-31", "2026-00-01", "2026-01-00", "12026-01-01", "2026-01-011"] {
        let t = triage::parse(&format!("KIND: action\nWHO: me\nDUE: {bad}")).unwrap();
        assert!(t.mine());
        assert_eq!(t.due, None);
    }
    assert_eq!(triage::parse("KIND: action\nDUE：2028-02-29 15:00").unwrap().due.as_deref(), Some("2028-02-29"));
}
