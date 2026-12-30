//! A proposal of the classifier that waits on the person is taken by a live dispatch rule
//! written later; one in the shadow leaves it to the person. (A file of its own: the rule
//! is read from CPT_CONFIG_DIR, which this process sets.)
use cpt::classify;
use cpt::handoff::Agent;
use cpt::intake::{self, Compartment, Ctx, Reader, Source};
use cpt::work::Handed;
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// CPT_CONFIG_DIR is the process's: one test at a time.
static CONFIG: Mutex<()> = Mutex::new(());

struct Mail;
impl Reader for Mail {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Ok(json!({ "messages": [{ "id": "1", "from": "x@vendor.test", "subject": "the plan for Q3" }] }))
    }
}

struct Sorter;
impl Agent for Sorter {
    fn ask(&self, _dir: &Path, _role: &str, _resume: Option<&str>, _task: &str, _ext: &str) -> Handed {
        Handed { llm: "codex".into(), run: Some("run-sorter".into()), answer: "company-c: a project plan".into(), ..Default::default() }
    }
}

#[test]
fn a_waiting_proposal_is_sent_on_once_a_live_dispatch_rule_is_written() {
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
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
    label("company-c", "[intake.from-me]\nkind = \"routed\"\nfrom = \"self/mail\"\nabout = \"C: project plans\"\n");
    std::env::set_var("CPT_CONFIG_DIR", &config);
    intake::poll(&Ctx { root: &root, state: &state, now: 1000, force: true }, None, &Mail).unwrap();
    let rule = |mode: &str| {
        fs::write(
            config.join("autonomy.toml"),
            format!("owner = \"P\"\n[[rule]]\ndecision = \"dispatch\"\ncompartment = \"self\"\nsource = \"self/mail\"\nmode = \"{mode}\"\n"),
        )
        .unwrap()
    };
    // The rule as cpt decides it where no key is named (the command adds the keys' turn).
    let by_rule = |a: &cpt::autonomy::Ask, _item: &Path| match cpt::autonomy::decide(&root, &state, &cpt::autonomy::load(&config).ok()?, a, 1002).ok()? {
        cpt::autonomy::Outcome::Live { by, .. } => Some(by),
        _ => None,
    };
    let other = cpt::CompartmentId::new("company-b").unwrap();
    assert!(classify::run_for(&root, &state, &Sorter, "program", 1000, &by_rule, Some(&other)).unwrap().is_empty());
    // No rule yet: proposed, and it waits.
    let out = classify::run(&root, &state, &Sorter, "program", 1000, &by_rule).unwrap();
    assert_eq!(out[0].outcome, "proposed");
    // A rule in the shadow does not take it.
    rule("shadow");
    assert!(classify::run(&root, &state, &Sorter, "program", 1001, &by_rule).unwrap().is_empty());
    assert_eq!(classify::proposals(&root, &state).unwrap().len(), 1);
    // A live one does, in the rule's name.
    rule("live");
    let out = classify::run(&root, &state, &Sorter, "program", 1002, &by_rule).unwrap();
    assert_eq!((out[0].outcome, out[0].to.as_deref()), ("sent", Some("company-c")));
    assert!(classify::proposals(&root, &state).unwrap().is_empty());
    assert_eq!(fs::read_dir(root.join("company-c/inbox/from-me")).unwrap().count(), 1);
    let log = serde_json::to_string(&cpt::audit::read(&root, None, None).unwrap()).unwrap();
    assert!(log.contains("policy:"), "{log}");
}

/// Mail for two companies, by the sender's domain.
struct Both;
impl Reader for Both {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Ok(json!({ "messages": [
            { "id": "1", "from": "x@b.example", "subject": "the price list" },
            { "id": "2", "from": "y@c.example", "subject": "the plan for Q3" },
        ] }))
    }
}

struct ForB;
impl Agent for ForB {
    fn ask(&self, _dir: &Path, _role: &str, _resume: Option<&str>, _task: &str, _ext: &str) -> Handed {
        Handed { llm: "codex".into(), run: Some("run-sorter".into()), answer: "company-b: a price list".into(), ..Default::default() }
    }
}

const PULL: &str = "kind = \"pull\"\nfrom = \"chatgpt:gmail\"\ntool = \"search_emails\"\nitems = \"/messages\"\nid = \"/id\"\nfirst = \"emit\"\n";

/// A tree where a filter holds everything that comes into company-b: its program is not the
/// pinned one, so it does not run, and a filter that cannot answer holds (on every OS).
fn tree(self_label: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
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
    label("self", self_label);
    for c in ["company-b", "company-c"] {
        label(c, &format!("[intake.from-me]\nkind = \"routed\"\nfrom = \"self/mail\"\nabout = \"{c}'s own mail\"\n"));
    }
    fs::write(
        config.join("filters.toml"),
        format!(
            "[filter.gate]\ncommand = [\"{}\"]\nsha256 = \"{}\"\nstages = [\"intake\"]\ncompartments = [\"company-b\"]\n",
            base.join("no-such-filter").display(),
            "0".repeat(64)
        ),
    )
    .unwrap();
    std::env::set_var("CPT_CONFIG_DIR", &config);
    (t, root, state, config)
}

fn files(dir: &Path) -> usize {
    fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn an_item_a_route_sends_where_a_filter_holds_it_waits_where_it_came_in_until_a_person_lets_it_through() {
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let routes = "[[intake.mail.route]]\nto = \"company-b\"\nfield = \"/from\"\ndomains = [\"b.example\"]\n[[intake.mail.route]]\nto = \"company-c\"\nfield = \"/from\"\ndomains = [\"c.example\"]\n";
    let recipe = "[recipe.read]\non = [\"mail\"]\ngoal = \"read {path}\"\nartifact = [\"work/{sid}.md\"]\n";
    let (_t, root, state, _config) = tree(&format!("personal = true\nallow = [\"codex\", \"chatgpt:gmail\"]\n[intake.mail]\n{PULL}{routes}{recipe}"));
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let out = intake::poll(&Ctx { root: &root, state: &state, now: 1000, force: true }, None, &Both).unwrap();
    let o = &out[0];
    // What no filter stops goes on; what company-b's filter holds does not land there.
    assert!(o.ok, "{:?}", o.error);
    assert_eq!((o.routed.get("company-c"), o.routed.get("company-b"), o.held_routes.get("company-b")), (Some(&1), None, Some(&1)));
    assert_eq!((files(&root.join("company-c/inbox/from-me")), files(&root.join("company-b/inbox/from-me")), files(&root.join("self/inbox/mail"))), (1, 0, 1));
    assert!(o.works.is_empty(), "it waits: the compartment it came into does not work on it either ({:?})", o.works);
    let waiting = classify::proposals(&root, &state).unwrap();
    assert_eq!((waiting.len(), waiting[0]["state"].as_str(), waiting[0]["held_for"].as_str()), (1, Some("held by a filter"), Some("company-b")));
    // Nothing moves it while it is held: not the next poll, not a person's dispatch.
    assert!(classify::release_held(&root, &state).unwrap().is_empty());
    let item = waiting[0]["item"].as_str().unwrap().to_owned();
    let why = classify::decide(&root, &state, &item, classify::Decide::To(b.clone()), "person:test").unwrap_err();
    assert!(why.message.contains("a filter holds it") && why.message.contains("cpt filter pass company-b"), "{}", why.message);
    assert_eq!(files(&root.join("company-b/inbox/from-me")), 0);
    // The person lets it through: it goes on, in the route's name, and leaves where it waited.
    let held = cpt::filter::list(&state, &b);
    cpt::filter::pass(&root, &state, &b, &held[0].sha256, "person:test", "it is company-b's").unwrap();
    assert!(classify::release_held_for(&root, &state, Some(&b)).unwrap().is_empty());
    let went = classify::release_held(&root, &state).unwrap();
    assert_eq!((went.len(), went[0].outcome, went[0].to.as_deref()), (1, "sent", Some("company-b")));
    assert_eq!((files(&root.join("company-b/inbox/from-me")), files(&root.join("self/inbox/mail"))), (1, 0));
    assert!(classify::proposals(&root, &state).unwrap().is_empty());
    assert!(classify::release_held(&root, &state).unwrap().is_empty(), "sent once");
    let log = cpt::audit::read(&root, None, None).unwrap();
    let held_row = log.iter().find(|l| l["event"] == "held").expect("the log says it was kept back");
    assert_eq!(
        (held_row["compartment"].as_str(), held_row["for"].as_str(), held_row["sha256"].as_str(), held_row["by"].as_str()),
        (Some("self"), Some("company-b"), Some(held[0].sha256.as_str()), Some("intake:self/mail"))
    );
    let sent = log.iter().find(|l| l["event"] == "classified" && l["sent"] == "company-b").expect("and that it went on");
    // The person asked for it last (the dispatch above): it goes in the person's name.
    assert_eq!((sent["how"].as_str(), sent["by"].as_str()), (Some("a filter let it through"), Some("person:test")));
}

#[test]
fn a_rule_is_not_asked_about_a_proposal_a_filter_keeps_back() {
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let sorter = "[role.sorter]\nllms = [\"codex\"]\nwrite = []\nshell = false\nconnections = []\n";
    let (_t, root, state, config) =
        tree(&format!("personal = true\nallow = [\"codex\", \"chatgpt:gmail\"]\n{sorter}[intake.mail]\n{PULL}classify = \"sorter\"\n"));
    fs::write(
        config.join("autonomy.toml"),
        "owner = \"P\"\n[[rule]]\ndecision = \"dispatch\"\ncompartment = \"self\"\nsource = \"self/mail\"\nmode = \"live\"\n",
    )
    .unwrap();
    intake::poll(&Ctx { root: &root, state: &state, now: 1000, force: true }, None, &Mail).unwrap();
    let asked = Cell::new(0);
    let by_rule = |a: &cpt::autonomy::Ask, item: &Path| {
        asked.set(asked.get() + 1);
        assert!(item.is_file(), "the rule's keys are given the item where it waits: {}", item.display());
        match cpt::autonomy::decide(&root, &state, &cpt::autonomy::load(&config).ok()?, a, 1002).ok()? {
            cpt::autonomy::Outcome::Live { by, .. } => Some(by),
            _ => None,
        }
    };
    let b = cpt::CompartmentId::new("company-b").unwrap();
    // The classifier names company-b; its filter holds the item: no rule decides, nothing lands.
    let out = classify::run(&root, &state, &ForB, "program", 1000, &by_rule).unwrap();
    assert_eq!((out[0].outcome, out[0].to.as_deref(), asked.get()), ("held", Some("company-b"), 0));
    assert!(classify::run(&root, &state, &ForB, "program", 1001, &by_rule).unwrap().is_empty(), "and it is not asked about again while held");
    assert_eq!((asked.get(), files(&root.join("company-b/inbox/from-me"))), (0, 0));
    assert!(!state.join("autonomy/decided.json").exists(), "no decision of the rule was used");
    // Let through, it is a proposal again, and the live rule takes it.
    let held = cpt::filter::list(&state, &b);
    cpt::filter::pass(&root, &state, &b, &held[0].sha256, "person:test", "it is company-b's").unwrap();
    assert_eq!(classify::release_held(&root, &state).unwrap()[0].outcome, "proposed");
    let out = classify::run(&root, &state, &ForB, "program", 1002, &by_rule).unwrap();
    assert_eq!((out[0].outcome, out[0].to.as_deref(), asked.get()), ("sent", Some("company-b"), 1));
    assert_eq!(files(&root.join("company-b/inbox/from-me")), 1);
}

#[test]
fn a_personal_drop_route_held_by_a_receiver_filter_waits_until_passed() {
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let personal = "personal = true\n[intake.mail]\nkind = \"drop\"\n[[intake.mail.route]]\nto = \"company-b\"\nfield = \"/text\"\nany = [\"secret\"]\n[recipe.local]\non = [\"mail\"]\ngoal = \"Handle {path}\"\nartifact = [\"work/{sid}.md\"]\n";
    let (_t, root, state, _config) = tree(personal);
    let self_id = cpt::CompartmentId::new("self").unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    intake::put(&root, &state, &self_id, "mail", "memo.md", "secret plan", "program").unwrap();
    let out = intake::poll(&Ctx { root: &root, state: &state, now: 1000, force: true }, None, &Mail).unwrap();
    let o = out.iter().find(|o| o.compartment == "self" && o.source == "mail").unwrap();
    assert!(o.ok && o.held_routes.get("company-b") == Some(&1) && o.routed.is_empty(), "{o:?}");
    assert!(root.join("self/inbox/mail/memo.md").exists());
    assert_eq!(files(&root.join("company-b/inbox/from-me")), 0);
    assert!(cpt::work::load(&root, &self_id).unwrap().is_empty() && cpt::work::load(&root, &b).unwrap().is_empty());

    let waiting = classify::proposals(&root, &state).unwrap();
    assert_eq!((waiting.len(), waiting[0]["state"].as_str(), waiting[0]["held_for"].as_str()), (1, Some("held by a filter"), Some("company-b")));

    let held = cpt::filter::list(&state, &b);
    cpt::filter::pass(&root, &state, &b, &held[0].sha256, "person:test", "ok").unwrap();
    let went = classify::release_held(&root, &state).unwrap();
    assert_eq!((went.len(), went[0].outcome, went[0].to.as_deref()), (1, "sent", Some("company-b")));
    assert!(!root.join("self/inbox/mail/memo.md").exists());
    let b_files: Vec<String> =
        fs::read_dir(root.join("company-b/inbox/from-me")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(b_files.len(), 1);
    assert!(b_files[0].ends_with(".md"), "{b_files:?}");
}
