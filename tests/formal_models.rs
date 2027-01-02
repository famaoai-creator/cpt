//! The formal models' folder (docs/formal): a change adds a model by adding one file, so two
//! changes that each add one merge with git alone; check_all.py finds each model, makes the
//! table from what the files say, and refuses a model that says nothing or takes a number.
#![cfg(unix)]
use std::fs;
use std::path::Path;
use std::process::Command;
#[path = "support/tree.rs"]
mod tree;

/// A model as the README asks for it, that passes.
const MODEL: &str = r#""""What it is about, in a line.

Code: src/some.rs `one`,
  `other`
Property: one | the other, never both
Result: holds in all 3 states
"""
import sys

if __name__ == "__main__":
    sys.exit(0)
"#;

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

/// A repository with the folder's shared files as they are here, and none of its models
/// (running them all is the operator's check, not this test's).
fn repository(dir: &Path) {
    let formal = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal");
    for f in ["check_all.py", "explore.py", "README.md", "work/README.md"] {
        tree::write(dir, &format!("docs/formal/{f}"), &fs::read_to_string(formal.join(f)).unwrap());
    }
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "base"]);
}

/// check_all.py of the repository at `dir`: whether it passed, and all it said.
fn check_all(dir: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new("python3").arg("docs/formal/check_all.py").args(args).current_dir(dir).output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn two_branches_that_each_add_a_model_merge_with_git_alone() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    repository(dir);
    for name in ["lease_renewal", "queue_order"] {
        git(dir, &["checkout", "-q", "-b", name, "main"]);
        tree::write(dir, &format!("docs/formal/work/{name}.py"), MODEL);
        // Each branch is whole by itself: nothing else is to be written for its model.
        let (ok, said) = check_all(dir, &[]);
        assert!(ok && said.contains("1 models, 0 failed"), "{said}");
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", name]);
    }
    git(dir, &["checkout", "-q", "main"]);
    git(dir, &["merge", "-q", "--no-edit", "lease_renewal"]);
    git(dir, &["merge", "-q", "--no-edit", "queue_order"]);

    let (ok, said) = check_all(dir, &[]);
    assert!(ok && said.contains("2 models, 0 failed"), "{said}");
    let (ok, table) = check_all(dir, &["--list"]);
    assert!(ok, "{table}");
    for name in ["lease_renewal", "queue_order"] {
        let row = format!(
            "| `work/{name}.py` | src/some.rs `one`, `other` | one \\| the other, never both | holds in all 3 states | `python3 docs/formal/work/{name}.py` |"
        );
        assert!(table.contains(&row), "{table}");
    }
}

#[test]
fn a_new_model_without_its_description_or_with_a_number_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    repository(dir);
    let refused = |name: &str, text: &str, why: &str| {
        let rel = format!("docs/formal/work/{name}.py");
        tree::write(dir, &rel, text);
        for args in [&[][..], &["--list"]] {
            let (ok, said) = check_all(dir, args);
            assert!(!ok && said.contains(&format!("FAIL work/{name}.py: ")) && said.contains(why), "{args:?}: {said}");
        }
        fs::remove_file(dir.join(rel)).unwrap();
    };
    refused("queue_order", &MODEL.replace("Property:", "About:"), "lacks Property:");
    refused("queue_order", &MODEL.replace("Result: holds in all 3 states", "Result:"), "lacks Result:");
    refused("queue_order", "if __name__ == \"__main__\":\n    pass\n", "lacks Code:, Property:, Result:");
    refused("e99_queue_order", MODEL, "has no number");

    // A numbered model from before keeps its name; its README describes it.
    tree::write(dir, "docs/formal/work/e14_rounds.py", "if __name__ == \"__main__\":\n    pass\n");
    let (ok, said) = check_all(dir, &[]);
    assert!(ok && said.contains("ok   work/e14_rounds.py"), "{said}");
}

#[test]
fn ci_rejects_skipped_models_even_when_local_checks_allow_them() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    repository(dir);
    tree::write(dir, "docs/formal/work/example_z3.py", MODEL);
    // -S leaves site packages out even on machines with z3 installed.
    for (args, success) in [(vec![], true), (vec!["--require-all"], false)] {
        let o = Command::new("python3").args(["-I", "-S", "docs/formal/check_all.py"]).args(args).current_dir(dir).output().unwrap();
        assert_eq!(o.status.success(), success);
        assert!(String::from_utf8_lossy(&o.stdout).contains("0 models, 0 failed, 1 skipped"));
    }
}

// Each prefix is replayed in a new managed tree. Read state back from the
// persisted history after every edge, even on refusal.
#[test]
fn replay_model_edges_in_rust() {
    use cpt::{autonomy, queue, work, CompartmentId};
    use work::{Criterion, Status, Verdict};
    type Edge = (Vec<String>, String, String, Option<String>);
    let out = Command::new("python3").args(["-B", "docs/formal/work/transition_replay.py", "--vectors"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let cases: std::collections::BTreeMap<String, Vec<Edge>> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(cases.keys().map(String::as_str).collect::<Vec<_>>(), ["hold", "queue", "work"]);
    for (name, edges) in cases {
        assert!(!edges.is_empty());
        for (prefix, source, action, target) in edges {
            let t = tree::Tree::new();
            t.label("b", "b", "");
            let p = work::Place { root: t.root.clone(), dir: t.root.join("b"), compartment: CompartmentId::new("b").unwrap() };
            let by = "person:test";
            let id = match name.as_str() {
                "work" => work::open(&p, "review", vec![Criterion::Ask("ready?".into())], by).unwrap(),
                "queue" => queue::put(&p.root, &t.state, &p.compartment, queue::Kind::Answer, "test", &[], "run:r", false, 1).unwrap(),
                _ => String::new(),
            };
            let state = || -> String {
                match name.as_str() {
                    "work" => {
                        let w = work::show(&p, &id).unwrap();
                        match w.status {
                            Status::Open => "open",
                            Status::Delivered if w.pending_review().next().is_some() => "pending",
                            Status::Delivered => "passed",
                            Status::Accepted => "accepted",
                            Status::Rejected => "rejected",
                        }
                        .into()
                    }
                    "queue" => {
                        let q = queue::get(&t.state, &id).unwrap();
                        match q.state {
                            queue::State::Answered => "answered".into(),
                            queue::State::Closed => "closed".into(),
                            queue::State::Open => q.answer_attempt.unwrap_or_else(|| "idle".into()),
                        }
                    }
                    _ => if autonomy::held(&t.state, &["all".into()]).unwrap().is_some() { "held" } else { "clear" }.into(),
                }
            };
            let apply = |op: &str| -> bool {
                match op {
                    "deliver" => work::deliver(&p, &id, "", by).is_ok(),
                    "pass" | "fail" => work::check_result(&p, &id, 0, op == "pass", "review", by).is_ok(),
                    "accept" | "reject" | "rework" => work::verdict(
                        &p,
                        &id,
                        match op {
                            "accept" => Verdict::Accept,
                            "reject" => Verdict::Reject,
                            _ => Verdict::Rework,
                        },
                        "review",
                        by,
                    )
                    .is_ok(),
                    "retract" => work::retract(&p, &id, "review", by).is_ok(),
                    "hold" => autonomy::hold(&t.root, &t.state, "all", "pause", by).unwrap(),
                    "lift" => autonomy::unhold(&t.root, &t.state, "all", by).unwrap(),
                    "close" => {
                        let q = queue::get(&t.state, &id).unwrap();
                        queue::decided_elsewhere(&t.root, &t.state, &q.subject, "done", by, 2).unwrap();
                        q.state != queue::get(&t.state, &id).unwrap().state
                    }
                    "human" => queue::answer(&t.root, &t.state, &t.config, &id, "", "yes", by, "terminal", 2).is_ok(),
                    _ => {
                        let (from, to) = match op {
                            "claim" => (None, Some("in_progress")),
                            "preflight" => (Some("in_progress"), None),
                            "shadow" | "agent_failed" | "foreign" | "empty_answer" | "escalate" | "no_verdict" => (Some("in_progress"), Some(op)),
                            "evaluate" => (Some("in_progress"), Some("evaluated")),
                            "changed" => (Some("in_progress"), Some("authority_changed")),
                            "error" => (Some("evaluated"), Some("policy_error")),
                            "deny" => (Some("evaluated"), Some("policy_changed")),
                            _ => panic!("{op}"),
                        };
                        queue::attempt(&t.state, &queue::get(&t.state, &id).unwrap(), from, to).unwrap()
                    }
                }
            };
            for op in &prefix {
                assert!(apply(op), "{prefix:?} at {op}");
            }
            assert_eq!(state(), source, "{prefix:?}");
            // A rejected operation must not change hidden fields such as
            // evidence or the answer body while leaving the status intact.
            let snapshot = || match name.as_str() {
                "work" => serde_json::to_value(work::show(&p, &id).unwrap()).unwrap(),
                "queue" => queue::at_terminal(&queue::get(&t.state, &id).unwrap()),
                _ => serde_json::to_value(autonomy::holds(&t.state).unwrap()).unwrap(),
            };
            let before = target.is_none().then(snapshot);
            assert_eq!(apply(&action), target.is_some(), "{name}: {source} + {action}");
            if let Some(saved) = before {
                assert_eq!(snapshot(), saved, "{prefix:?} + {action}");
            }
            assert_eq!(state(), target.unwrap_or(source), "{prefix:?} + {action}");
        }
    }
}

#[test]
fn stale_review_cannot_cross_redelivery_or_retraction() {
    use cpt::work::{self, Criterion, Verdict};
    let t = tree::Tree::new();
    t.label("b", "b", "");
    let p = work::Place { root: t.root.clone(), dir: t.root.join("b"), compartment: cpt::CompartmentId::new("b").unwrap() };
    let by = "person:test";
    let id = work::open(&p, "review", vec![Criterion::Ask("ready?".into())], by).unwrap();
    work::deliver(&p, &id, "", by).unwrap();
    let first = work::show(&p, &id).unwrap();
    work::review_verdict(&p, &first, Verdict::Rework, "revise", by).unwrap();
    work::deliver(&p, &id, "", by).unwrap();
    let second = work::show(&p, &id).unwrap();
    let stale = |w: &work::Work| {
        assert!(work::review_result(&p, w, 0, true, "old", by).is_err());
        assert!(work::review_verdict(&p, w, Verdict::Reject, "old", by).is_err());
    };
    stale(&first);
    assert!(work::show(&p, &id).unwrap().evidence.is_empty());
    assert!(work::review_result(&p, &second, 1, true, "missing", by).is_err());
    work::review_result(&p, &second, 0, true, "yes", by).unwrap();
    work::review_verdict(&p, &second, Verdict::Accept, "ok", by).unwrap();
    work::retract(&p, &id, "reconsider", by).unwrap();
    stale(&second);
}

#[test]
fn delegation_is_rechecked_after_selection() {
    use cpt::autonomy::{self, Ask, Considered, Outcome};
    for change in ["same", "policy", "hold", "lift", "corrupt"] {
        let t = tree::Tree::new();
        let policy = t.config.join("autonomy.toml");
        fs::write(&policy, "owner='P'\n[[rule]]\ndecision='update'\ncompartment='*'\nwhat=['tool']\nmode='live'\n").unwrap();
        let p = autonomy::load(&t.config).unwrap();
        let a = Ask { decision: "update", compartment: "*", subject: "x", what: "tool", actor: Some("program"), ..Default::default() };
        let now = 1_765_368_000;
        let Considered::Rule(r) = autonomy::consider(&t.state, &p, &a, now).unwrap() else { panic!("no rule") };
        match change {
            "policy" => fs::write(&policy, "owner='P'\n").unwrap(),
            "corrupt" => fs::write(&policy, "[broken").unwrap(),
            "hold" | "lift" => {
                autonomy::hold(&t.root, &t.state, "all", "stop", "person:t").unwrap();
                if change == "lift" {
                    autonomy::unhold(&t.root, &t.state, "all", "person:t").unwrap();
                }
            }
            _ => {}
        }
        let result = autonomy::record(&t.root, &t.state, &p, &a, &r, now + 1);
        let live = matches!(change, "same" | "lift");
        assert_eq!(matches!(result, Ok(Outcome::Live { .. })), live, "{change}: {result:?}");
        assert_eq!(autonomy::ledger(&t.state).unwrap().len(), usize::from(live));
    }
}

#[test]
fn compartment_phase_and_rights_across_time_close_and_restore() {
    use cpt::{
        expiry::{allows, Phase, Use},
        label::{Label, Status},
    };
    let mut label = Label::parse("compartment='b'\nuntil='2027-03-31'\ngrace='1d'\n").unwrap();
    for status in [Status::Active, Status::Closing, Status::Closed, Status::Restoring] {
        label.status = status;
        for (day, expected) in [("2027-03-30", Phase::Open), ("2027-03-31", Phase::Open), ("2027-04-01", Phase::Grace), ("2027-04-02", Phase::Ended)] {
            let phase = label.phase(day);
            assert_eq!(
                phase,
                match status {
                    Status::Active => expected,
                    Status::Closed => Phase::Closed,
                    Status::Closing | Status::Restoring => Phase::Closing,
                }
            );
            for (usage, read) in [
                (Use::Any, false),
                (Use::Tool("write"), false),
                (Use::OwnRead, true),
                (Use::Session, true),
                (Use::Tool("list"), true),
                (Use::Tool("inspect"), true),
            ] {
                assert_eq!(allows(&label, phase, usage).is_ok(), phase == Phase::Open || (phase == Phase::Grace && read));
            }
        }
    }
}

#[test]
fn crashed_claim_waits_for_a_person_and_only_preflight_can_retry() {
    use cpt::queue;
    let t = tree::Tree::new();
    t.label("b", "b", "");
    let c = cpt::CompartmentId::new("b").unwrap();
    let id = queue::put(&t.root, &t.state, &c, queue::Kind::Answer, "question", &[], "run:r", false, 1).unwrap();
    let q = queue::get(&t.state, &id).unwrap();
    let mut stale = q.clone();
    stale.title = queue::Said::new("different", false);
    assert!(!queue::attempt(&t.state, &stale, None, Some("in_progress")).unwrap());
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        let claim = || {
            barrier.wait();
            queue::attempt(&t.state, &q, None, Some("in_progress")).unwrap()
        };
        let second = s.spawn(claim);
        assert_ne!(claim(), second.join().unwrap());
    });
    let after_restart = queue::get(&t.state, &id).unwrap();
    assert_eq!(after_restart.answer_attempt.as_deref(), Some("in_progress"));
    assert!(!queue::attempt(&t.state, &after_restart, None, Some("in_progress")).unwrap());
    queue::answer(&t.root, &t.state, &t.config, &id, "", "human", "person:test", "terminal", 2).unwrap();
    assert!(!queue::attempt(&t.state, &q, Some("in_progress"), Some("evaluated")).unwrap());
    assert!(queue::answer(&t.root, &t.state, &t.config, &id, "", "late", "rule:test", "rule:test", 3).is_err());
    assert_eq!(queue::get(&t.state, &id).unwrap().answer.unwrap().by, "person:test");
}

#[test]
fn all_question_gates_agree_on_scope_and_required_choices() {
    use cpt::queue::{self, Kind, State};
    let t = tree::Tree::new();
    let c = cpt::CompartmentId::new("b").unwrap();
    let id = queue::put(&t.root, &t.state, &c, Kind::Answer, "question", &[], "run:r", false, 1).unwrap();
    let mut q = queue::get(&t.state, &id).unwrap();
    for state in [State::Open, State::Closed, State::Answered] {
        q.state = state;
        for kind in [Kind::Answer, Kind::Inform, Kind::Decide] {
            q.kind = kind;
            for source in ["run:r", "ext:dialog", "cpt"] {
                q.from = source.into();
                for flags in 0..8 {
                    q.carries = flags & 1 != 0;
                    q.person_only = flags & 2 != 0;
                    let choices = flags & 4 != 0;
                    q.options = if choices { vec!["yes".into()] } else { Vec::new() };
                    let open = state == State::Open;
                    let ordinary = flags & 3 == 0;
                    let automatic = kind == Kind::Answer && source != "cpt";
                    // Kept for the operator: an extension's question alone, and by a rule alone.
                    let reserved = kind == Kind::Answer && source == "ext:dialog" && flags & 3 == 2;
                    assert_eq!(q.answer_candidate(), open && ((ordinary && automatic) || reserved));
                    assert_eq!(q.remote_reply(), open && ordinary && kind != Kind::Inform);
                    for via in ["terminal", "channel", "rule:agent"] {
                        for word in ["yes", "other"] {
                            let free = kind == Kind::Answer && source != "ext:dialog";
                            let permitted = open && (ordinary || via == "terminal" || (reserved && via == "rule:agent")) && (!choices || free || word == "yes");
                            assert_eq!(q.answer_gate(word, "note", via).is_ok(), permitted, "{state:?} {kind:?} {source} {flags} {via} {word}");
                        }
                    }
                }
            }
        }
    }
}
