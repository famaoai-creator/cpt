//! A change that is the person's (a wider label, a rule of the policy), proposed by an agent
//! or a program: it waits in the person's queue and is applied by their one word.
use cpt::proposal;
use std::fs;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

/// A tree with company-b; the tree, its config and state folders.
fn tree() -> (Tree, std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let t = Tree::new();
    t.label("company-b", "company-b", "allow = []\n");
    let (root, state, config) = (t.root.clone(), t.state.clone(), t.config.clone());
    (t, root, state, config)
}

#[test]
fn a_proposed_label_waits_in_the_queue_and_only_the_person_applies_it() {
    let (_t, root, state, config) = tree();
    std::env::set_var("CPT_CONFIG_DIR", &config);
    let wider = "compartment = \"company-b\"\nallow = [\"claude\"]\n";
    assert!(proposal::propose_label(&root, &state, "company-b", wider, "", "program", 1).is_err(), "a proposal says why");
    let p = proposal::propose_label(&root, &state, "company-b", wider, "to read its mail with Claude", "program", 1).unwrap();
    // The same proposal twice is one.
    assert_eq!(proposal::propose_label(&root, &state, "company-b", wider, "again", "program", 2).unwrap().id, p.id);
    let (_other, other, _, _) = tree();
    assert!(cpt::queue::sync(&other, &state, 2).unwrap().is_empty());
    assert!(proposal::decide(&other, &state, &config, &p.id, "reject", "person:test", &|_| true).is_err());
    let qs = cpt::queue::sync(&root, &state, 3).unwrap();
    let q = qs.iter().find(|q| q.subject == format!("proposal:{}", p.id)).expect("in the queue");
    assert_eq!(q.options, vec!["apply", "reject"]);
    let title = q.title.own().unwrap_or_default();
    assert!(title.contains("+ allow = [\"claude\"]") && title.contains("to read its mail"), "{title}");
    let known = |n: &str| n == "claude";
    // A rule, an agent or a program does not apply it.
    for by in ["policy:r-1 (owner P)", "agent:run-1", "program"] {
        assert!(proposal::decide(&root, &state, &config, &p.id, "apply", by, &known).is_err(), "{by}");
    }
    proposal::decide(&root, &state, &config, &p.id, "apply", "person:me", &known).unwrap();
    assert_eq!(fs::read_to_string(root.join("company-b/.label.toml")).unwrap(), wider);
    assert!(proposal::waiting(&state).unwrap().is_empty());
    let log = serde_json::to_string(&cpt::audit::read(&root, None, None).unwrap()).unwrap();
    assert!(log.contains("label-changed") && log.contains("person:me"), "{log}");
}

#[test]
fn a_proposal_written_against_an_older_label_or_policy_is_not_applied() {
    let (_t, root, state, config) = tree();
    let p = proposal::propose_label(&root, &state, "company-b", "compartment = \"company-b\"\nallow = [\"claude\"]\n", "why", "program", 1).unwrap();
    fs::write(root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = []\n# edited\n").unwrap();
    assert!(proposal::decide(&root, &state, &config, &p.id, "apply", "person:me", &|_| true).is_err());
    // A policy proposal: checked as cpt loads it, then added in the person's name.
    fs::write(config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    assert!(
        proposal::propose_policy(&root, &config, &state, &b, "[[rule]]\ndecision = \"policy\"\n", "why", "program", 1).is_err(),
        "a rule cpt refuses is not proposed"
    );
    let rule = "[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-b\"\nmode = \"shadow\"\n";
    let p = proposal::propose_policy(&root, &config, &state, &b, rule, "classify mail", "program", 1).unwrap();
    proposal::decide(&root, &state, &config, &p.id, "apply", "person:me", &|_| true).unwrap();
    assert!(fs::read_to_string(config.join("autonomy.toml")).unwrap().contains("decision = \"dispatch\""));
    assert!(cpt::autonomy::load(&config).is_ok());
    let r =
        proposal::propose_policy(&root, &config, &state, &b, "[[rule]]\ndecision = \"accept\"\ncompartment = \"company-b\"\n", "why", "program", 2).unwrap();
    proposal::decide(&root, &state, &config, &r.id, "reject", "person:me", &|_| true).unwrap();
    assert!(!fs::read_to_string(config.join("autonomy.toml")).unwrap().contains("\"accept\""));
}

#[test]
fn a_proposal_shows_each_change_with_its_table_and_says_when_it_widens() {
    let (_t, root, state, config) = tree();
    let both = "compartment = \"company-b\"\nallow = [\"claude\"]\n[role.reader]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\n[role.writer]\nllms = [\"claude\"]\nconnections = []\nwrite = [\"work\"]\nshell = false\n";
    fs::write(root.join("company-b/.label.toml"), both).unwrap();
    // The writer's `connections = []` goes (every connection); the reader still has the same line.
    let p = proposal::propose_label(
        &root,
        &state,
        "company-b",
        &both.replace("connections = []\nwrite = [\"work\"]", "write = [\"work\"]"),
        "needs Gmail",
        "program",
        1,
    )
    .unwrap();
    let qs = cpt::queue::sync(&root, &state, 2).unwrap();
    let q = qs.iter().find(|q| q.subject == format!("proposal:{}", p.id)).expect("in the queue");
    let title = q.title.own().unwrap_or_default();
    assert!(title.contains("- [role.writer] connections = []"), "{title}");
    assert!(title.contains("WIDENS role.writer"), "{title}");
    // A change larger than the person is shown is not proposed; a policy longer either.
    let many: String = (0..41).map(|i| format!("[role.r{i}]\nshell = false\n")).collect();
    assert!(proposal::propose_label(&root, &state, "company-b", &format!("{both}{many}"), "many roles", "program", 3).is_err());
    let b = cpt::CompartmentId::new("company-b").unwrap();
    fs::write(config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    let rules = "[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-b\"\nmode = \"shadow\"\n".repeat(11);
    assert!(proposal::propose_policy(&root, &config, &state, &b, &rules, "many rules", "program", 3).is_err());
}

#[test]
fn a_proposal_that_widens_is_not_applied_from_a_channel() {
    let (_t, root, state, config) = tree();
    let wider = "compartment = \"company-b\"\nallow = [\"claude\"]\n";
    let p = proposal::propose_label(&root, &state, "company-b", wider, "to read mail", "program", 1).unwrap();
    let err = proposal::decide(&root, &state, &config, &p.id, "apply", "person:me@company-b/slack", &|_| true).unwrap_err();
    assert!(err.contains("terminal"), "{err}");
    // Rejecting it there is fine; so is applying one that only narrows.
    proposal::decide(&root, &state, &config, &p.id, "reject", "person:me@company-b/slack", &|_| true).unwrap();
    fs::write(root.join("company-b/.label.toml"), wider).unwrap();
    let narrower = "compartment = \"company-b\"\nallow = []\n";
    let n = proposal::propose_label(&root, &state, "company-b", narrower, "no LLM for now", "program", 2).unwrap();
    proposal::decide(&root, &state, &config, &n.id, "apply", "person:me@company-b/slack", &|_| true).unwrap();
    assert_eq!(fs::read_to_string(root.join("company-b/.label.toml")).unwrap(), narrower);
}

#[test]
fn two_policy_proposals_written_against_one_policy_answered_at_once_apply_one_and_refuse_the_other() {
    // The terminal and the console answering at once: before, both read the same policy,
    // both passed its check, and the later write lost the earlier rule (docs/formal/autonomy A4).
    for round in 0..8 {
        let (_t, root, state, config) = tree();
        fs::write(config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
        let b = cpt::CompartmentId::new("company-b").unwrap();
        let rule = |d: &str| format!("[[rule]]\ndecision = \"{d}\"\ncompartment = \"company-b\"\nmode = \"shadow\"\n");
        let p1 = proposal::propose_policy(&root, &config, &state, &b, &rule("dispatch"), "why", "program", 1).unwrap();
        let p2 = proposal::propose_policy(&root, &config, &state, &b, &rule("capture"), "why", "program", 1).unwrap();
        let go = std::sync::Arc::new(std::sync::Barrier::new(2));
        let run = |id: String| {
            let (root, state, config, go) = (root.clone(), state.clone(), config.clone(), go.clone());
            std::thread::spawn(move || {
                go.wait();
                proposal::decide(&root, &state, &config, &id, "apply", "person:me", &|_| true).is_ok()
            })
        };
        let (a, b) = (run(p1.id.clone()), run(p2.id.clone()));
        let (a, b) = (a.join().unwrap(), b.join().unwrap());
        assert!(a != b, "round {round}: exactly one applies (the other was written against the policy before it)");
        let policy = fs::read_to_string(config.join("autonomy.toml")).unwrap();
        assert_eq!(policy.contains("\"dispatch\""), a, "round {round}: {policy}");
        assert_eq!(policy.contains("\"capture\""), b, "round {round}: {policy}");
    }
}

#[test]
fn a_label_or_policy_proposal_changed_since_it_was_proposed_is_not_applied() {
    // A writer of <state>/proposals.json changing a proposal's text: the extension grant
    // already refuses it (its sha256 is audited when proposed); a label and a policy did not
    // (docs/formal/autonomy A4).
    let (_t, root, state, config) = tree();
    let tamper = |id: &str, text: &str| {
        let path = state.join("proposals.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for p in v["items"].as_array_mut().unwrap() {
            if p["id"] == id {
                p["text"] = serde_json::json!(text);
            }
        }
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    };
    // A label proposal, tampered to widen further than what was proposed.
    let wider = "compartment = \"company-b\"\nallow = [\"claude\"]\n";
    let p = proposal::propose_label(&root, &state, "company-b", wider, "to read mail", "program", 1).unwrap();
    tamper(&p.id, "compartment = \"company-b\"\nallow = [\"claude\", \"codex\"]\n");
    let err = proposal::decide(&root, &state, &config, &p.id, "apply", "person:me", &|_| true).unwrap_err();
    assert!(err.contains("changed since it was proposed"), "{err}");
    assert_eq!(fs::read_to_string(root.join("company-b/.label.toml")).unwrap(), "compartment = \"company-b\"\nallow = []\n", "the label is unchanged");
    // A policy proposal, tampered the same way.
    fs::write(config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let rule = "[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-b\"\nmode = \"shadow\"\n";
    let q = proposal::propose_policy(&root, &config, &state, &b, rule, "classify mail", "program", 1).unwrap();
    tamper(&q.id, "[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-b\"\nmode = \"live\"\n");
    let err = proposal::decide(&root, &state, &config, &q.id, "apply", "person:me", &|_| true).unwrap_err();
    assert!(err.contains("changed since it was proposed"), "{err}");
    assert_eq!(fs::read_to_string(config.join("autonomy.toml")).unwrap(), "owner = \"P\"\n", "the policy is unchanged");
}

#[test]
fn the_audited_target_and_base_are_checked_even_when_the_text_is_unchanged() {
    let (_t, root, state, config) = tree();
    fs::write(config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let rule = "[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-b\"\nmode = \"shadow\"\n";
    let p = proposal::propose_policy(&root, &config, &state, &b, rule, "classify mail", "program", 1).unwrap();
    let path = state.join("proposals.json");
    let original = fs::read(&path).unwrap();
    for field in ["compartment", "base_sha256", "ext"] {
        let mut data: serde_json::Value = serde_json::from_slice(&original).unwrap();
        data["items"][0][field] = "different".into();
        fs::write(&path, data.to_string()).unwrap();
        let err = proposal::decide(&root, &state, &config, &p.id, "apply", "person:test", &|_| true).unwrap_err();
        assert!(err.contains("changed since it was proposed"), "{err}");
    }
    assert_eq!(fs::read_to_string(config.join("autonomy.toml")).unwrap(), "owner = \"P\"\n");
}

#[test]
fn resubmitting_an_unaudited_proposal_requires_a_fresh_decision() {
    let (_t, root, state, config) = tree();
    let (_other, r, s, _) = tree();
    let text = "compartment = \"company-b\"\nallow = [\"claude\"]\n";
    let mut old = proposal::propose_label(&r, &s, "company-b", text, "why", "program", 1).unwrap();
    old.tree = cpt::store::tree_identity(&root).unwrap();
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("proposals.json"), serde_json::json!({"next":2,"items":[old]}).to_string()).unwrap();
    let apply = |id: &str| proposal::decide(&root, &state, &config, id, "apply", "person:test", &|_| true);
    assert!(apply(&old.id).is_err());
    let fresh = proposal::propose_label(&root, &state, "company-b", text, "why", "program", 2).unwrap();
    assert_ne!(old.id, fresh.id);
    let pending = proposal::waiting(&state).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, fresh.id);
    assert!(apply(&old.id).is_err());
    assert_eq!(proposal::propose_label(&root, &state, "company-b", text, "why", "program", 3).unwrap().id, fresh.id);
    apply(&fresh.id).unwrap();
}
