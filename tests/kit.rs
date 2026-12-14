//! Kits: a packaged way of working. Installing puts its declarations and pinned sources in
//! place (governed: nothing runs on its own until the person accepts); what would grant it
//! only requests, and `cpt kit status` says whether the person's files say it yet.
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

const PROCESS: &str = r#"schema = "cpt.process/1"
name = "fix-issue"
version = 1
start = "implement"
final = ["done"]
open_on = { inbox = "issues" }

[state.implement]
work = "fix"

[fact."gh.checks"]
from = "source:gh"

[[edge]]
from = "implement"
to = "wait_ci"
cause = { work = "accepted" }

[[edge]]
from = "wait_ci"
to = "done"
cause = { fact = "gh.checks", is = { status = "success" } }
"#;

const KIT: &str = r#"schema = "cpt.kit/1"
name = "software-factory"
version = 1
description = "issue -> PR -> CI -> merge"
processes = ["processes/fix-issue.toml"]
programs = ["bin/dev-tool"]

[source.gh]
command = ["bin/gh-checks"]
hosts = ["api.github.com"]
every = "5m"

[request]
label = """
[intake.issues]
kind = "drop"

[recipe.fix]
goal = "fix {path} ({matter}) {why}"
artifact = ["work/fix/{sid}.md"]
"""
connections = """
[github]
effects = { "create_pull_request" = "reversible", "merge_pull_request" = "irreversible" }
"""
autonomy = """
[[rule]]
decision = "act"
tools = ["create_*"]
mode = "live"
"""
"#;

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
    kit: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state, kit) = (base.join("tree"), base.join("config"), base.join("state"), base.join("kit"));
        for d in [root.join("b"), config.clone(), state.clone(), kit.join("processes"), kit.join("bin")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\n").unwrap();
        fs::write(kit.join("kit.toml"), KIT).unwrap();
        fs::write(kit.join("processes/fix-issue.toml"), PROCESS).unwrap();
        tree::program(&kit.join("bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[]}'\n");
        fs::write(kit.join("bin/dev-tool"), "# connector helper\n").unwrap();
        T { _t: t, base, root, config, state, kit }
    }

    fn cpt(&self, args: &[&str], session: Option<&str>) -> (bool, Value, String) {
        let mut c = tree::cpt();
        c.args(args).current_dir(&self.root).stdin(Stdio::null()).env("HOME", &self.base).env("CPT_CONFIG_DIR", &self.config).env("CPT_STATE_DIR", &self.state);
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }
}

#[test]
fn a_kit_installs_what_narrows_and_only_requests_what_would_grant() {
    let t = T::new();
    let kit = t.kit.to_str().unwrap();
    let (ok, v, all) = t.cpt(&["kit", "check", kit], None);
    assert!(ok && v["processes"][0]["process"] == "fix-issue", "{all}");
    let sha = v["processes"][0]["sha256"].as_str().unwrap().to_owned();
    // A session may not install one.
    let (ok, _, _) = t.cpt(&["kit", "install", kit], Some("company-b"));
    assert!(!ok);
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    assert_eq!(fs::read_to_string(t.config.join("processes/fix-issue.toml")).unwrap(), PROCESS);
    let sources = fs::read_to_string(t.config.join("sources.toml")).unwrap();
    let installed = t.config.join("kits/software-factory/bin/gh-checks");
    assert!(installed.is_file() && sources.contains(&installed.display().to_string()) && sources.contains("api.github.com"), "{sources}");
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/bin/dev-tool")).unwrap(), "# connector helper\n");
    assert_eq!(cpt::matter::sources(&t.config).unwrap()["gh"].sha256, cpt::runtime::sha256_file(&installed).unwrap());
    // Nothing that grants was written.
    assert!(!t.config.join("autonomy.toml").exists() && !t.config.join("connections.toml").exists());
    assert_eq!(fs::read_to_string(t.root.join("b/.label.toml")).unwrap(), "compartment = \"company-b\"\n");
    // Governed: unattended runs wait for the person to accept the change.
    assert!(cpt::ext::fingerprint(&t.config).keys().any(|k| k.starts_with("kits/")));
    // The requests, none adopted yet.
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    assert!(!ok && v["all_adopted"] == false, "{all}");
    let reqs = v["requests"].as_array().unwrap();
    assert_eq!(reqs.len(), 3);
    let label_text = reqs[0]["text"].as_str().unwrap();
    assert!(label_text.contains(&sha) && label_text.contains("[recipe.fix]"), "{label_text}");
    // The person adopts them (here: writes the texts as given).
    fs::write(t.root.join("b/.label.toml"), format!("compartment = \"company-b\"\n{label_text}")).unwrap();
    fs::write(t.config.join("connections.toml"), "[github]\nkind = \"connector\"\nurl = \"https://api.githubcopilot.com/mcp/\"\neffects = { \"create_pull_request\" = \"reversible\", \"merge_pull_request\" = \"irreversible\" }\n").unwrap();
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"act\"\ntools = [\"create_*\"]\nmode = \"live\"\n").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    assert!(ok && v["all_adopted"] == true, "{all}");
    // Without a compartment the label request cannot be compared: status says how to.
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory"], None);
    assert!(!ok && v["all_adopted"] == false && v["hint"].as_str().is_some_and(|h| h.contains("--compartment")), "{all}");
    // The label now uses the process, and it holds.
    let (ok, v, all) = t.cpt(&["process", "list"], None);
    assert!(ok && v["items"][0]["ok"] == true, "{all}");
    // Installing again is the same; another declaration under the same file name is refused.
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    fs::write(t.kit.join("processes/fix-issue.toml"), PROCESS.replace("version = 1", "version = 2")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(!ok && all.contains("does not overwrite"), "{all}");
    let (ok, v, _) = t.cpt(&["kit", "list"], None);
    assert!(ok && v["items"][0]["kit"] == "software-factory");
}

#[test]
fn a_kit_that_pins_its_own_programs_or_reaches_outside_its_folder_is_refused() {
    let t = T::new();
    fs::write(t.kit.join("kit.toml"), KIT.replace("command = [\"bin/gh-checks\"]", "command = [\"bin/gh-checks\"]\nsha256 = \"00\"")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("give no sha256"), "{all}");
    fs::write(t.kit.join("kit.toml"), KIT.replace("processes = [\"processes/fix-issue.toml\"]", "processes = [\"../x.toml\"]")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("without '..'"), "{all}");
}

#[test]
fn kit_check_catches_a_label_or_connector_request_that_would_not_run() {
    let t = T::new();
    // A role may narrow the label, never widen it: dev must be in allow.
    let with_role = KIT.replace("[intake.issues]", "[role.implementer]\nconnections = [\"dev\"]\n\n[intake.issues]");
    fs::write(t.kit.join("kit.toml"), with_role).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("not in allow"), "{all}");
    // A process action on a connector the kit declares needs a covering effect.
    fs::write(t.kit.join("kit.toml"), KIT).unwrap();
    fs::write(t.kit.join("processes/fix-issue.toml"), PROCESS.replace("work = \"fix\"", "work = \"fix\"\nactions = [\"github:delete_repo\"]")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("declares no effect"), "{all}");
    // An effect covers the action as it does when the call is made (cpt_core::pattern):
    // `*_repo` covers it; `delete**` names nothing (it once covered "delete...").
    for (effect, covers) in [("*_repo", true), ("delete**", false)] {
        let k = KIT.replace("\"create_pull_request\" = \"reversible\"", &format!("\"{effect}\" = \"irreversible\", \"create_pull_request\" = \"reversible\""));
        fs::write(t.kit.join("kit.toml"), k).unwrap();
        let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
        assert_eq!(ok, covers, "{effect}: {all}");
    }
    fs::write(t.kit.join("kit.toml"), KIT).unwrap();
    // A connector helper under <config>/kits/<name>/ must be listed in programs.
    fs::write(t.kit.join("processes/fix-issue.toml"), PROCESS).unwrap();
    let bad = KIT.replace("connections = \"\"\"\n[github]", "connections = \"\"\"\n[helper]\nkind = \"connector\"\ncommand = \"python3\"\nargs = [\"<config>/kits/software-factory/bin/not-installed.py\"]\n\n[github]");
    fs::write(t.kit.join("kit.toml"), bad).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("not in programs"), "{all}");
}

const KIT2: &str = r#"schema = "cpt.kit/2"
name = "minutes"
version = 1

[requires]
"cpt.design/1" = { need = "required", why = "minutes HTML styling" }
"cpt.glossary/1" = { need = "optional" }
"#;

impl T {
    /// A cpt.kit/2 kit folder with `text` as its kit.toml.
    fn kit2(&self, text: &str) -> String {
        let d = self.base.join("kit2");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("kit.toml"), text).unwrap();
        d.display().to_string()
    }
    /// Every file under the compartment's folder, with its content.
    fn snapshot(&self, dir: &str) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(p: &std::path::Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for e in fs::read_dir(p).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    out.push((p.clone(), Vec::new()));
                    walk(&p, out);
                } else {
                    out.push((p.clone(), fs::read(&p).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root.join(dir), &mut out);
        out.sort();
        out
    }
}

#[test]
fn a_kit_2_declares_the_definition_types_it_needs_and_check_shows_them() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "check", &t.kit2(KIT2)], None);
    assert!(ok, "{all}");
    let r = v["requires"].as_array().unwrap();
    assert_eq!(r.len(), 2);
    assert!(r[0]["type"] == "cpt.design/1" && r[0]["need"] == "required" && r[0]["why"] == "minutes HTML styling", "{v}");
    assert!(r[1]["type"] == "cpt.glossary/1" && r[1]["need"] == "optional" && r[1]["why"].is_null(), "{v}");
}

#[test]
fn a_requirement_with_an_unknown_key_a_bad_type_or_too_many_entries_is_refused() {
    let t = T::new();
    for (bad, says) in [
        (KIT2.replace("need = \"optional\"", "need = \"optional\", min = 1"), "unknown field"),
        (KIT2.replace("need = \"optional\"", "need = \"maybe\""), "unknown variant"),
        (KIT2.replace("\"cpt.glossary/1\"", "\"glossary\""), "a definition type"),
        (KIT2.replace("\"cpt.glossary/1\"", "\"cpt.Glossary/01\""), "a definition type"),
        (KIT2.replace("why = \"minutes HTML styling\"", "why = \"two\\nlines\""), "one line"),
        (KIT2.replace("schema = \"cpt.kit/2\"", "schema = \"cpt.kit/9\""), "schema is"),
        (format!("{KIT2}{}", (0..40).map(|i| format!("\"cpt.t{i}/1\" = {{ need = \"optional\" }}\n")).collect::<String>()), "at most 32"),
    ] {
        let (ok, _, all) = t.cpt(&["kit", "check", &t.kit2(&bad)], None);
        assert!(!ok && all.contains(says), "{says}: {all}");
    }
}

#[test]
fn a_kit_1_is_unchanged_and_may_not_carry_requires() {
    let t = T::new();
    // The software factory (cpt.kit/1) still checks, with no requirements.
    let (ok, v, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(ok && v["requires"].as_array().unwrap().is_empty(), "{all}");
    // [requires] is cpt.kit/2's.
    let (ok, _, all) = t.cpt(&["kit", "check", &t.kit2(&KIT2.replace("cpt.kit/2", "cpt.kit/1"))], None);
    assert!(!ok && all.contains("[requires] is cpt.kit/2"), "{all}");
}

#[test]
fn install_records_the_requirements_and_status_says_which_definitions_the_compartment_has() {
    let t = T::new();
    let dir = t.kit2(KIT2);
    let (ok, v, all) = t.cpt(&["kit", "install", &dir], None);
    assert!(ok && v["next"].as_str().unwrap().contains("cpt def add"), "{all}");
    // Installing brings no definitions.
    assert!(!t.root.join("b/defs").exists());
    // Without a compartment: unknown, so not satisfied.
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes"], None);
    assert!(!ok && v["requires_satisfied"] == false && v["requires"][0]["present"].is_null(), "{all}");
    // The required design is missing in company-b: status says so, and exits 1.
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], None);
    assert!(!ok && v["requires"][0]["present"] == false && v["missing_required"][0] == "cpt.design/1", "{all}");
    assert!(v["requires_hint"].as_str().unwrap().contains("cpt def add company-b"), "{v}");
    // The compartment adds the design (the optional glossary may stay missing): satisfied.
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::defs::put(&t.root, &b, "schema = \"cpt.design/1\"\nname = \"house\"\n", cpt::defs::Put::Add, "person:me").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], None);
    assert!(ok && v["requires_satisfied"] == true && v["requires"][0]["names"][0] == "house" && v["requires"][1]["present"] == false, "{all}");
    let (_, v, _) = t.cpt(&["kit", "list"], None);
    assert_eq!(v["items"][0]["requires"][0]["type"], "cpt.design/1");
}

#[test]
fn kit_status_never_writes_to_the_compartment() {
    let t = T::new();
    t.cpt(&["kit", "install", &t.kit2(KIT2)], None);
    let before = t.snapshot("b");
    for _ in 0..2 {
        t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], None);
    }
    assert_eq!(before, t.snapshot("b"));
    assert!(!t.root.join("b/defs").exists());
}

#[test]
fn a_session_cannot_read_another_compartments_definitions_through_kit_status() {
    let t = T::new();
    fs::create_dir_all(t.root.join("c")).unwrap();
    fs::write(t.root.join("c/.label.toml"), "compartment = \"company-c\"\n").unwrap();
    t.cpt(&["kit", "install", &t.kit2(KIT2)], None);
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::defs::put(&t.root, &b, "schema = \"cpt.design/1\"\nname = \"secret-house\"\n", cpt::defs::Put::Add, "person:me").unwrap();
    // A session (of company-c) asking about company-b is refused, and learns nothing.
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], Some("company-c"));
    assert!(!ok && v.is_null() && !all.contains("secret-house") && all.contains("operator's"), "{all}");
}

#[test]
fn kit_status_takes_a_kit_name_not_a_path() {
    let tmp = tempfile::tempdir().unwrap();
    let err = cpt::kit::status(tmp.path(), &tmp.path().join("config"), "../outside", None).unwrap_err();
    assert!(err.contains("not a kit name"), "{err}");
}

#[test]
fn detach_and_reattach_preserve_shared_declarations_and_operator_changes() {
    let t = T::new();
    let install = ["kit", "install", t.kit.to_str().unwrap()];
    assert!(t.cpt(&install, None).0);
    let private = t.config.join("kits/software-factory");
    let shared = t.config.join("sources.toml");
    let before = fs::read(&shared).unwrap();
    let pin = t.config.join("processes/fix-issue.toml");
    let detach = ["kit", "detach", "software-factory"];
    let restore = ["kit", "reattach", "software-factory"];
    assert!(!t.cpt(&detach, Some("company-b")).0);
    assert!(!t.cpt(&["kit", "detach", "../other"], None).0);
    let (ok, v, log) = t.cpt(&detach, None);
    assert!(ok, "{log}");
    assert_eq!(v["schema"], "cpt.kit-placement/1");
    assert_eq!(v["detached"], true);
    assert_eq!(v["shared"]["sources"][0], "gh");
    assert!(!private.exists());
    assert!(t.cpt(&["kit", "list"], None).1["items"].as_array().unwrap().is_empty());
    assert_eq!(t.cpt(&["kit", "list", "detached"], None).1["items"][0]["kit"], "software-factory");
    assert!(!t.cpt(&install, None).0);
    assert!(!t.cpt(&detach, None).0);
    assert_eq!(fs::read(&shared).unwrap(), before);
    assert_eq!(fs::read_to_string(pin).unwrap(), PROCESS);
    for file in ["kits/software-factory", "kits/software-factory/bin/dev-tool"] {
        let error = cpt::ext::config_put(Some(&t.root), &t.config, &t.state, file, "x", None, "program").unwrap_err();
        assert!(error.to_string().contains("detached"), "{error}");
    }
    assert!(!private.exists());
    let copy = t.config.join("detached-kits/software-factory/bin/dev-tool");
    fs::write(&copy, "changed by operator").unwrap();
    fs::create_dir(&private).unwrap();
    assert!(!t.cpt(&restore, None).0);
    assert!(copy.exists());
    fs::remove_dir(&private).unwrap();
    let (ok, v, log) = t.cpt(&restore, None);
    assert!(ok, "{log}");
    assert_eq!(v["detached"], false);
    assert_eq!(fs::read_to_string(private.join("bin/dev-tool")).unwrap(), "changed by operator");
    assert!(!t.cpt(&restore, None).0);
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert_eq!(log.matches("placement-completed").count(), 2);
}

#[test]
#[cfg(unix)]
fn reattach_rejects_a_link_added_while_detached() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    assert!(t.cpt(&["kit", "detach", "software-factory"], None).0);
    let folder = t.config.join("detached-kits/software-factory");
    std::os::unix::fs::symlink(t.config.join("sources.toml"), folder.join("unexpected")).unwrap();
    assert!(!t.cpt(&["kit", "reattach", "software-factory"], None).0);
    assert!(folder.join("kit.toml").exists());
    assert!(!t.config.join("kits/software-factory").exists());
}

#[test]
fn placement_obeys_the_config_gate_before_moving_any_files() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    fs::write(
        t.config.join("gate.cedar"),
        r#"forbid (principal, action == Cpt::Action::"config", resource) when { context.file == "kits/software-factory/bin/dev-tool" };"#,
    )
    .unwrap();
    let (ok, _, log) = t.cpt(&["kit", "detach", "software-factory"], None);
    assert!(!ok && log.contains("dev-tool"), "{log}");
    assert!(t.config.join("kits/software-factory/kit.toml").exists());
    assert!(!t.config.join("detached-kits/software-factory").exists());
}

#[test]
fn install_preserves_unreadable_or_malformed_shared_sources() {
    let t = T::new();
    for content in [b"\xff".as_slice(), b"source = 1\n"] {
        fs::write(t.config.join("sources.toml"), content).unwrap();
        assert!(!t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
        assert_eq!(fs::read(t.config.join("sources.toml")).unwrap(), content);
        assert!(!t.config.join("processes/fix-issue.toml").exists());
    }
}
