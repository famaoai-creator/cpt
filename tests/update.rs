//! Updates installed by rule: a build merged on the base with its checks passed goes in by a
//! live `update` rule that names it, between the loops' runs; a check that fails puts the
//! previous one back by itself, holds the update and tells the person once.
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
