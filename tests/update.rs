//! Updates installed by rule: a build merged on the base with its checks passed goes in by a
//! live `update` rule that names it, between the loops' runs; a check that fails puts the
//! previous one back by itself, holds the update and tells the person once. What only the new
//! one would do next waits for the person, and its loops are watched once it is in.
#![cfg(unix)]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

/// A tool that answers `--version`, `settings` and `selftest`: `version` as its version,
/// `fails` the one that exits 3, `dropped` the rule ids its settings answer drops.
fn tool(version: &str, fails: &str, dropped: &str) -> String {
    format!(
        "#!/bin/sh\ncase \"$1\" in\n  {fails}) echo broken >&2; exit 3;;\n  --version) echo {version};;\n  settings) echo '{{\"ok\": true, \"dropped\": [{dropped}]}}';;\n  selftest) exit 0;;\nesac\n"
    )
}

struct T {
    t: tree::Tree,
    target: PathBuf,
}

impl T {
    /// A tree with compartment `ops`, the update `tool` of `<base>/bin/tool` (version 1 there)
    /// and its provenance; `rule`: a live update rule naming it.
    fn new(rule: bool) -> T {
        let t = tree::Tree::new();
        t.label("ops", "ops", "");
        let target = t.base.join("bin/tool");
        tree::program(&target, &tool("v1", "never", ""));
        let prov = t.base.join("libexec/provenance");
        tree::program(&prov, &format!("#!/bin/sh\ncat {}\n", t.base.join("answer.json").display()));
        let pin = cpt_client::sha256_file(&prov).unwrap();
        tree::w(
            &t.config.join("updates.toml"),
            &format!(
                "[update.tool]\ntarget = \"{}\"\nprovenance = [\"{}\"]\nprovenance_sha256 = \"{pin}\"\nbase = \"main\"\ncompartment = \"ops\"\nstart = [\"{{target}}\", \"--version\"]\nsettings = [\"{{target}}\", \"settings\"]\nself_test = [\"{{target}}\", \"selftest\"]\n",
                target.display(),
                prov.display()
            ),
        );
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
        if rule {
            tree::w(
                &t.config.join("autonomy.toml"),
                "owner = \"P\"\n[[rule]]\ndecision = \"update\"\ncompartment = \"*\"\nwhat = [\"tool\"]\nmode = \"live\"\n",
            );
        }
        T { t, target }
    }

    /// The build at `<base>/build/tool`, and the provenance's answer naming it.
    fn build(&self, text: &str, extra: &str) {
        let build = self.t.base.join("build/tool");
        tree::program(&build, text);
        let sha = cpt_client::sha256_file(&build).unwrap();
        let answer = format!(
            "{{\"schema\":\"cpt.update-candidate/1\",\"candidate\":\"{}\",\"sha256\":\"{sha}\",\"commit\":\"c0ffee\",\"base\":\"main\",\"checks_passed\":true,\"merged_at\":1000{extra}}}",
            build.display()
        );
        tree::w(&self.t.base.join("answer.json"), &answer);
    }

    fn run(&self) -> (Option<i32>, Value, String) {
        let o = self.t.cpt("").args(["update", "run", "tool"]).output().unwrap();
        (o.status.code(), serde_json::from_slice(&o.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    fn installed(&self) -> String {
        fs::read_to_string(&self.target).unwrap()
    }

    fn rows(&self, event: &str) -> Vec<Value> {
        cpt::audit::read(&self.t.root, None, None).unwrap().into_iter().filter(|l| l["event"] == event).collect()
    }
}

#[test]
fn a_build_on_the_base_with_its_checks_passed_goes_in_by_a_rule_that_names_it_and_is_recorded() {
    // Without a rule nothing changes: the person installs.
    let t = T::new(false);
    t.build(&tool("v2", "never", ""), "");
    let (code, _, err) = t.run();
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("for a person"), "{err}");
    assert_eq!(t.installed(), tool("v1", "never", ""));

    let t = T::new(true);
    // Not yet: a later commit marks it bad, or its checks did not pass.
    for extra in [",\"bad\":\"reverted by d00d\"", ",\"checks_passed\":false"] {
        t.build(&tool("v2", "never", ""), extra);
        let (code, v, err) = t.run();
        assert_eq!(code, Some(0), "{err}");
        assert!(v["waiting"].is_string(), "{v}");
        assert_eq!(t.installed(), tool("v1", "never", ""));
    }
    t.build(&tool("v2", "never", ""), "");
    let (code, v, err) = t.run();
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(v["installed"], true, "{v}");
    assert_eq!(v["changed"], serde_json::json!(["tool"]), "what it changes, as cpt ext status shows");
    assert_eq!(t.installed(), tool("v2", "never", ""));
    assert_eq!(fs::read_to_string(t.t.base.join("bin/tool.previous")).unwrap(), tool("v1", "never", ""), "the previous one is kept");
    let row = &t.rows("update-installed")[0];
    assert!(row["by"].as_str().unwrap().starts_with("policy:"), "{row}");
    assert_eq!((row["commit"].as_str(), row["from_sha256"] != row["to_sha256"]), (Some("c0ffee"), true));
    // Once in, it is current.
    let (_, v, _) = t.run();
    assert_eq!(v["current"], true, "{v}");
}

#[test]
fn a_build_that_fails_to_start_read_the_settings_or_pass_its_self_test_is_put_back_held_and_told() {
    let t = T::new(true);
    // A rule the current policy keeps, dropped by the new one: its settings check fails.
    let id = cpt::autonomy::load(&t.t.config).unwrap().rules[0].id.clone();
    for (check, build) in
        [("start", tool("v2", "--version", "")), ("settings", tool("v2", "never", &format!("{{\"id\": \"{id}\"}}"))), ("self-test", tool("v2", "selftest", ""))]
    {
        t.build(&build, "");
        let (code, v, err) = t.run();
        assert_eq!(code, Some(1), "{check}: {err}");
        assert_eq!((v["put_back"].as_bool(), v["check"].as_str()), (Some(true), Some(check)), "{v}");
        assert!(v["told"].is_string(), "the person is told: {v}");
        assert_eq!(t.installed(), tool("v1", "never", ""), "{check}: the previous one runs");
        // Held: further updates wait for the person.
        let (code, v, _) = t.run();
        assert_eq!(code, Some(0));
        assert!(v["skipped"].as_str().unwrap().contains("update:tool"), "{v}");
        cpt::autonomy::unhold(&t.t.root, &t.t.state, "update:tool", "person:test").unwrap();
    }
    assert_eq!(t.rows("update-put-back").len(), 3);
    assert!(t.rows("update-installed").is_empty());
}

#[test]
fn an_update_waits_while_a_loop_runs() {
    let t = T::new(true);
    tree::w(&t.t.config.join("loops.toml"), "[loop.x]\ncompartment = \"ops\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"exit 0\"]\nevery = \"5m\"\n");
    cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:test").unwrap();
    t.build(&tool("v2", "never", ""), "");
    let loops = cpt::loops::read(&t.t.config).unwrap();
    let running = cpt::loops::lock_all(&t.t.state, &loops, &[]).unwrap().expect("no loop runs yet");
    let (code, v, err) = t.run();
    assert_eq!(code, Some(0), "{err}");
    assert!(v["deferred"].as_str().unwrap().contains("a loop is running"), "{v}");
    assert_eq!(t.installed(), tool("v1", "never", ""));
    drop(running);
    let (_, v, _) = t.run();
    assert_eq!(v["installed"], true, "{v}");
}

#[test]
fn a_loop_that_runs_nothing_but_the_update_is_not_waited_for_and_any_other_is() {
    let t = T::new(true);
    // `up` runs only this update: its run is the update. `other` does other work too.
    let up = "[loop.up]\ncompartment = \"ops\"\nprogram = \"/bin/cpt\"\nargs = [\"update\", \"run\", \"tool\"]\nevery = \"5m\"\n";
    let other = "[loop.other]\ncompartment = \"ops\"\nprogram = \"/bin/cpt\"\nargs = [\"update\", \"run\", \"tool\", \"--then-work\"]\nevery = \"5m\"\n";
    for (loops, installs) in [(format!("{up}{other}"), false), (up.to_owned(), true)] {
        tree::w(&t.t.config.join("loops.toml"), &loops);
        cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:test").unwrap();
        t.build(&tool("v2", "never", ""), "");
        let read = cpt::loops::read(&t.t.config).unwrap();
        // Every loop is in its run, `up` among them (it is the one calling).
        let running = cpt::loops::lock_all(&t.t.state, &read, &[]).unwrap().unwrap();
        let (_, v, err) = t.run();
        assert_eq!(v["installed"] == true, installs, "{loops}: {v} {err}");
        drop(running);
    }
}

/// A kit folder at `kit` (with `bin/check` saying `old_check`, or none) and a build of it
/// whose `bin/check` says `new_check`, the update `kit` of it, its provenance and a live rule.
fn kit(t: &tree::Tree, kit: &Path, old_check: Option<&str>, new_check: &str) {
    t.label("ops", "ops", "");
    let build = t.base.join("build/kit");
    tree::program(&kit.join("bin/tool"), &tool("v1", "never", ""));
    if let Some(check) = old_check {
        tree::program(&kit.join("bin/check"), &format!("#!/bin/sh\n{check}\n"));
    }
    tree::program(&build.join("bin/tool"), &tool("v2", "never", ""));
    tree::program(&build.join("bin/check"), &format!("#!/bin/sh\n{new_check}\n"));
    let prov = t.base.join("provenance");
    let sha = cpt::update::digest(&build).unwrap().unwrap();
    let answer = format!(
        "{{\"schema\":\"cpt.update-candidate/1\",\"candidate\":\"{}\",\"sha256\":\"{sha}\",\"commit\":\"c1\",\"base\":\"main\",\"checks_passed\":true,\"merged_at\":1000}}",
        build.display()
    );
    tree::program(&prov, &format!("#!/bin/sh\necho '{answer}'\n"));
    let pin = cpt_client::sha256_file(&prov).unwrap();
    tree::w(
        &t.config.join("updates.toml"),
        &format!(
            "[update.kit]\ntarget = \"{}\"\nprovenance = [\"{}\"]\nprovenance_sha256 = \"{pin}\"\nbase = \"main\"\ncompartment = \"ops\"\nstart = [\"{{target}}/bin/tool\", \"--version\"]\nself_test = [\"{{target}}/bin/check\"]\n",
            kit.display(),
            prov.display()
        ),
    );
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    tree::w(&t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"update\"\ncompartment = \"*\"\nwhat = [\"kit\"]\nmode = \"live\"\n");
}

fn run_kit(t: &tree::Tree) -> Value {
    let o = t.cpt("").args(["update", "run", "kit"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

/// The text of the person's question `id`.
fn asked(t: &tree::Tree, id: &str) -> String {
    let q: Value = serde_json::from_str(&fs::read_to_string(t.state.join("queue/queue.json")).unwrap()).unwrap();
    q["questions"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["title"].as_str().unwrap().to_owned()
}

#[test]
fn a_changed_self_test_waits_for_the_person_with_its_difference_and_the_rest_goes_in_by_the_rule() {
    let t = tree::Tree::new();
    let dir = t.base.join("kit");
    kit(&t, &dir, Some("exit 0"), "exit 0 # new");
    let v = run_kit(&t);
    assert_eq!((v["installed"].as_bool(), &v["held_back"]), (Some(true), &serde_json::json!(["bin/check"])), "{v}");
    let title = asked(&t, v["asked"].as_str().expect("the person is asked once"));
    assert!(title.contains("- exit 0\n+ exit 0 # new"), "the request shows the difference: {title}");
    assert_eq!(fs::read_to_string(dir.join("bin/tool")).unwrap(), tool("v2", "never", ""));
    assert_eq!(fs::read_to_string(dir.join("bin/check")).unwrap(), "#!/bin/sh\nexit 0\n", "what the checks are stays");
    assert!(Path::new(&format!("{}.previous", dir.display())).is_dir());
    // The rule's next run has nothing more to do: the rest waits for the person.
    let v = run_kit(&t);
    assert_eq!((v["current"].as_bool(), v["waits_for_person"].as_bool()), (Some(true), Some(true)), "{v}");
}

#[test]
fn a_self_test_the_target_never_had_waits_for_the_person_and_is_not_held_against_the_build() {
    let t = tree::Tree::new();
    let dir = t.base.join("kit");
    // The new self-test would fail: a rule does not run what the person has not taken in.
    kit(&t, &dir, None, "exit 1");
    let v = run_kit(&t);
    assert_eq!((v["installed"].as_bool(), v["put_back"].as_bool()), (Some(true), None), "{v}");
    assert!(!dir.join("bin/check").exists());
    assert!(asked(&t, v["asked"].as_str().unwrap()).contains("+ exit 1"));
    assert!(cpt::autonomy::held(&t.state, &["update:kit".to_owned()]).unwrap().is_none());
}

#[test]
fn a_kit_among_the_operators_files_goes_in_accepted_and_no_copy_lies_among_them() {
    let t = tree::Tree::new();
    let dir = t.config.join("kits/factory");
    kit(&t, &dir, Some("exit 0"), "exit 0");
    let v = run_kit(&t);
    assert_eq!(v["installed"], true, "{v}");
    assert_eq!(v["changed"], serde_json::json!(["kits/factory/bin/tool"]), "{v}");
    assert!(cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap().accepted, "what the rule installed stands accepted");
    assert_eq!(fs::read_dir(t.config.join("kits")).unwrap().count(), 1, "no .previous or .next among the operator's files");
    assert!(t.state.join("updates/kit.previous/bin/tool").is_file());
}

#[test]
fn an_update_rule_names_its_update_and_no_other_rule_installs_one() {
    let t = tree::Tree::new();
    for (policy, refused) in [
        ("[[rule]]\ndecision = \"update\"\ncompartment = \"*\"\n", true),
        ("[[rule]]\ndecision = \"update\"\ncompartment = \"ops\"\nwhat = [\"tool\"]\n", true),
        ("[[rule]]\ndecision = \"update\"\ncompartment = \"*\"\nwhat = [\"tool\"]\n", false),
    ] {
        tree::w(&t.config.join("autonomy.toml"), &format!("owner = \"P\"\n{policy}"));
        assert_eq!(cpt::autonomy::load(&t.config).is_err(), refused, "{policy}");
    }
    let p = cpt::autonomy::load(&t.config).unwrap();
    let ask = |what| cpt::autonomy::Ask { decision: "update", compartment: "*", subject: "x", what, actor: Some("program"), ..Default::default() };
    let took = |a| matches!(cpt::autonomy::consider(&t.state, &p, &a, 1_765_368_000).unwrap(), cpt::autonomy::Considered::Rule(_));
    assert!(took(ask("tool")) && !took(ask("other")));
    // Changing what is installed and how it is checked is the person's to accept.
    assert!(cpt::ext::rule_may_accept("updates.toml").is_err());
}

#[test]
fn an_invalid_settings_answer_puts_the_previous_build_back() {
    for answer in ["truncated", "{}", r#"{"ok":false,"dropped":[]}"#, r#"{"ok":true,"dropped":[{}]}"#] {
        let t = T::new(true);
        let build = tool("v2", "never", "").replace(r#"{"ok": true, "dropped": []}"#, answer);
        t.build(&build, "");
        let (code, v, err) = t.run();
        assert_eq!(code, Some(1), "{answer}: {v} {err}");
        assert_eq!((v["put_back"].as_bool(), v["check"].as_str()), (Some(true), Some("settings")), "{answer}: {v}");
        assert_eq!(t.installed(), tool("v1", "never", ""));
        assert!(t.rows("update-installed").is_empty());
    }
}

/// [`tool`], that answers `preview` with `items`.
fn foretelling(version: &str, items: &str) -> String {
    tool(version, "never", "").replace("  --version)", &format!("  preview) echo '{{\"items\": [{items}]}}';;\n  --version)"))
}

impl T {
    /// More keys of the update, and loop `x` (`program`, every 5 minutes), accepted.
    fn declare(&self, keys: &str, program: &str) {
        let p = self.t.config.join("updates.toml");
        tree::w(&p, &format!("{}{keys}\n", fs::read_to_string(&p).unwrap()));
        tree::w(
            &self.t.config.join("loops.toml"),
            &format!("[loop.x]\ncompartment = \"ops\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"{program}\"]\nevery = \"5m\"\n"),
        );
        cpt::ext::accept(Some(&self.t.root), &self.t.config, &self.t.state, "person:test").unwrap();
    }

    fn update(&self) -> cpt::update::Update {
        cpt::update::read(&self.t.config).unwrap().remove(0)
    }

    /// The build goes in, decided by the person; nothing is watched yet.
    fn install(&self) -> Value {
        let u = self.update();
        cpt::update::install(&self.t.root, &self.t.config, &self.t.state, &u, &cpt::update::candidate(&u).unwrap(), "person:test", false).unwrap()
    }

    /// What is left to watch is settled, `watch` seconds from now at the latest.
    fn settle(&self, watch: i64) -> Option<Value> {
        let u = cpt::update::Update { watch, ..self.update() };
        cpt::update::watch::settle(&self.t.root, &self.t.config, &self.t.state, &u).unwrap()
    }

    fn loop_runs(&self) {
        self.t.cpt("").args(["loop", "run", "x"]).output().unwrap();
    }

    fn hold(&self, scope: &str, by: &str) {
        assert!(cpt::autonomy::hold(&self.t.root, &self.t.state, scope, "why", by).unwrap());
    }
}

const REHEARSE: &str = "rehearse = [\"{target}\", \"preview\"]";

#[test]
fn what_only_the_new_build_would_do_next_waits_for_the_person() {
    let t = T::new(true);
    t.declare(REHEARSE, "exit 0");
    let (both, new) = (r#"{"says": "m1 asks for a write"}"#, r#"{"says": "m2 is held: cannot tell", "hold": "matter:ops/m2"}"#);
    tree::program(&t.target, &foretelling("v1", both));
    t.build(&foretelling("v2", &format!("{both}, {new}")), "");
    let (code, v, err) = t.run();
    assert_eq!((code, v["waits_for_person"].as_bool()), (Some(0), Some(true)), "{v} {err}");
    assert_eq!(v["foreseen"]["items"], serde_json::json!([{ "says": "m2 is held: cannot tell", "hold": "matter:ops/m2" }]), "only what differs");
    assert_eq!(t.installed(), foretelling("v1", both), "nothing was swapped");
    let title = asked(&t.t, v["asked"].as_str().unwrap());
    assert!(title.contains("m2 is held: cannot tell") && !title.contains("m1 asks") && title.contains("cpt update run tool"), "{title}");
    // Asked once; the update is not held, so a build that does no more than this one goes in.
    let (_, v, _) = t.run();
    assert_eq!((v["waits_for_person"].as_bool(), v["current"].as_bool()), (Some(true), Some(false)), "{v}");
    t.build(&foretelling("v3", both), "");
    let (_, v, err) = t.run();
    assert_eq!(v["installed"], true, "{v} {err}");
    // The person takes in what is foreseen.
    t.build(&foretelling("v4", &format!("{both}, {new}")), "");
    let v = t.install();
    assert_eq!((v["installed"].as_bool(), v["foreseen"]["items"].as_array().map(Vec::len)), (Some(true), Some(1)), "{v}");
    assert_eq!(t.installed(), foretelling("v4", &format!("{both}, {new}")));
}

#[test]
fn a_build_that_cannot_rehearse_never_goes_in_and_one_with_nothing_to_compare_with_is_all_new() {
    let t = T::new(true);
    t.declare(REHEARSE, "exit 0");
    // The one in place cannot rehearse: everything the new one says is new, and it is said why.
    t.build(&foretelling("v2", r#"{"says": "m1 asks for a write"}"#), "");
    let (_, v, err) = t.run();
    assert_eq!(v["waits_for_person"], true, "{v} {err}");
    assert!(v["foreseen"]["note"].as_str().unwrap().contains("could not rehearse"), "{v}");
    t.build(&foretelling("v3", ""), "");
    assert_eq!(t.run().1["installed"], true, "it would do nothing");
    for broken in [tool("v4", "preview", ""), tool("v5", "never", ""), foretelling("v6", r#"{"hold": "matter:ops/m1"}"#)] {
        t.build(&broken, "");
        let (code, v, err) = t.run();
        assert_eq!((code, v["check"].as_str(), v["told"].is_string()), (Some(1), Some("rehearse"), true), "{v} {err}");
        assert_eq!(t.installed(), foretelling("v3", ""));
        assert!(!t.t.base.join("bin/tool.next").exists());
        cpt::autonomy::unhold(&t.t.root, &t.t.state, "update:tool", "person:test").unwrap();
    }
}

#[test]
fn an_update_whose_loops_no_longer_run_well_is_put_back_held_and_told() {
    let t = T::new(true);
    // The loop runs the tool: version 2 passes its checks, and fails at its work.
    t.declare("watch = \"10m\"", &format!("{} work", t.target.display()));
    t.loop_runs();
    t.build(&tool("v2", "work", ""), "");
    assert_eq!(t.install()["installed"], true);
    t.loop_runs();
    let v = t.settle(0).unwrap();
    assert_eq!((v["put_back"].as_bool(), v["check"].as_str()), (Some(true), Some("watch")), "{v}");
    assert!(v["error"].as_str().unwrap().contains("loop x (exit 3)") && v["told"].is_string(), "{v}");
    assert_eq!(t.installed(), tool("v1", "never", ""));
    assert!(t.run().1["skipped"].as_str().unwrap().contains("update:tool"));
    assert!(t.settle(0).is_none(), "settled once");
    assert_eq!(t.rows("update-put-back").len(), 1);

    // Started and not come back, a good run is there by the end of the watch: it stays.
    cpt::autonomy::unhold(&t.t.root, &t.t.state, "update:tool", "person:test").unwrap();
    t.loop_runs();
    t.build(&tool("v3", "never", ""), "");
    t.install();
    t.loop_runs();
    let v = t.settle(600).unwrap();
    assert_eq!((v["installed"].as_bool(), &v["watched"]["loops"]), (Some(true), &serde_json::json!(["x"])), "{v}");
    assert_eq!((t.installed(), t.rows("update-watched").len()), (tool("v3", "never", ""), 1));
}

#[test]
fn only_a_hold_cpt_puts_after_the_update_and_nobody_foresaw_puts_it_back() {
    let t = T::new(true);
    t.declare(&format!("watch = \"10m\"\n{REHEARSE}"), "exit 0");
    let v1 = foretelling("v1", "");
    tree::program(&t.target, &v1);
    t.loop_runs();
    t.hold("matter:ops/m1", "matter");
    t.build(&foretelling("v2", r#"{"says": "m2 is held", "hold": "matter:ops/m2"}"#), "");
    t.install();
    // Held before, foreseen, or put by the person: none of it is the new one's fault.
    cpt::autonomy::unhold(&t.t.root, &t.t.state, "matter:ops/m1", "cpt").unwrap();
    for (scope, by) in [("matter:ops/m1", "matter"), ("matter:ops/m2", "matter"), ("compartment:other", "person:test")] {
        t.hold(scope, by);
    }
    t.loop_runs();
    assert!(t.settle(600).unwrap()["watched"].is_object());

    t.build(&v1, "");
    t.install();
    t.hold("matter:ops/m3", "matter");
    // Not while a loop runs: it would begin on one version and end on the other.
    let loops = cpt::loops::read(&t.t.config).unwrap();
    let running = cpt::loops::lock_all(&t.t.state, &loops, &[]).unwrap().unwrap();
    std::thread::scope(|s| {
        let settled = s.spawn(|| t.settle(600).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(t.installed(), v1, "the loop still runs");
        drop(running);
        let v = settled.join().unwrap();
        assert_eq!(v["put_back"], true, "{v}");
        assert!(v["error"].as_str().unwrap().contains("matter:ops/m3"), "{v}");
    });
    assert!(t.installed().contains("echo v2"), "the one before is back");
}

#[test]
fn a_watch_cut_short_is_settled_by_the_next_run_and_one_replaced_since_is_dropped() {
    let t = T::new(true);
    t.declare("watch = \"10m\"", "exit 0");
    t.loop_runs();
    t.build(&tool("v2", "never", ""), "");
    let mut c = t.t.cpt("");
    let child = c.args(["update", "run", "tool"]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while t.rows("update-installed").is_empty() {
        assert!(std::time::Instant::now() < until, "the build went in");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(std::process::Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap().success());
    let v: Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
    assert!(v["installed"] == true && v["watching"].as_str().unwrap().contains("x (not started)"), "{v}");
    // Held or not, the next run settles it before anything else.
    t.hold("update:tool", "person:test");
    t.loop_runs();
    let (_, v, err) = t.run();
    assert_eq!(v["watched"]["loops"], serde_json::json!(["x"]), "{v} {err}");
    assert!(t.run().1["skipped"].is_string());

    t.build(&tool("v3", "never", ""), "");
    t.install();
    tree::program(&t.target, "#!/bin/sh\nexit 0\n");
    assert!(t.settle(0).is_none(), "the person put another one there: it is left alone");
    assert_eq!(t.installed(), "#!/bin/sh\nexit 0\n");
}

#[test]
fn a_kit_put_back_by_the_watch_stands_accepted() {
    let t = tree::Tree::new();
    let dir = t.config.join("kits/factory");
    kit(&t, &dir, Some("exit 0"), "exit 0");
    let p = t.config.join("updates.toml");
    tree::w(&p, &format!("{}watch = \"10m\"\n", fs::read_to_string(&p).unwrap()));
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let u = cpt::update::read(&t.config).unwrap().remove(0);
    let c = cpt::update::candidate(&u).unwrap();
    cpt::update::install(&t.root, &t.config, &t.state, &u, &c, "person:test", false).unwrap();
    cpt::autonomy::hold(&t.root, &t.state, "matter:ops/m1", "why", "matter").unwrap();
    let v = cpt::update::watch::settle(&t.root, &t.config, &t.state, &u).unwrap().unwrap();
    assert_eq!(v["put_back"], true, "{v}");
    assert_eq!(fs::read_to_string(dir.join("bin/tool")).unwrap(), tool("v1", "never", ""));
    assert!(cpt::ext::standing(Some(&t.root), &t.config, &t.state).unwrap().accepted, "the loops are not stopped by it");
}

#[test]
fn a_watch_that_is_no_time_or_too_long_is_refused() {
    let t = T::new(false);
    let text = fs::read_to_string(t.t.config.join("updates.toml")).unwrap();
    for (watch, ok) in [("1s", true), ("24h", true), ("0s", false), ("25h", false), ("soon", false)] {
        let r = cpt::update::parse(&format!("{text}watch = \"{watch}\"\n"), &t.t.config);
        assert_eq!(r.is_ok(), ok, "{watch}: {r:?}");
    }
    assert!(cpt::update::parse(&format!("{text}rehearse = [\"preview\"]\n"), &t.t.config).unwrap_err().contains("rehearse starts with"));
}
