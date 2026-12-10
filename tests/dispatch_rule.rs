//! A proposal of the classifier that waits on the person is taken by a live dispatch rule
//! written later; one in the shadow leaves it to the person. (A file of its own: the rule
//! is read from CPT_CONFIG_DIR, which this process sets.)
use cpt::classify;
use cpt::handoff::Agent;
use cpt::intake::{self, Compartment, Ctx, Reader, Source};
use cpt::work::Handed;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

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
    // No rule yet: proposed, and it waits.
    let out = classify::run(&root, &state, &Sorter, "program", 1000).unwrap();
    assert_eq!(out[0].outcome, "proposed");
    // A rule in the shadow does not take it.
    rule("shadow");
    assert!(classify::run(&root, &state, &Sorter, "program", 1001).unwrap().is_empty());
    assert_eq!(classify::proposals(&root, &state).unwrap().len(), 1);
    // A live one does, in the rule's name.
    rule("live");
    let out = classify::run(&root, &state, &Sorter, "program", 1002).unwrap();
    assert_eq!((out[0].outcome, out[0].to.as_deref()), ("sent", Some("company-c")));
    assert!(classify::proposals(&root, &state).unwrap().is_empty());
    assert_eq!(fs::read_dir(root.join("company-c/inbox/from-me")).unwrap().count(), 1);
    let log = serde_json::to_string(&cpt::audit::read(&root, None, None).unwrap()).unwrap();
    assert!(log.contains("policy:"), "{log}");
}
