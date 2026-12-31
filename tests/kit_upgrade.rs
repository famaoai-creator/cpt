//! Upgrading an installed kit from its index (`cpt kit upgrade <name>`, no directory):
//! the kit's origin record says which index it came from, the newest version past the
//! installed one is decided on (person, or a live `update` rule naming the kit — opt-in,
//! as every `update`), fetched verified and screened, and applied. The decision comes
//! before anything is carried, and what is carried is exactly the hash that was decided on.
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
#[path = "support/tree.rs"]
mod tree;

const PROCESS: &str = r#"schema = "cpt.process/1"
name = "w"
version = 1
start = "s"
final = ["done"]
open_on = { inbox = "issues" }

[state.s]
work = "x"

[[edge]]
from = "s"
to = "done"
cause = { work = "accepted" }
"#;

/// A kit folder at `dir` at `version`: kit.toml, one process, one program, one skill.
fn kit_folder(dir: &Path, version: u32) {
    fs::create_dir_all(dir.join("processes")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::create_dir_all(dir.join("skills/fix-ci")).unwrap();
    fs::write(
        dir.join("kit.toml"),
        format!("schema = \"cpt.kit/1\"\nname = \"meeting-minutes\"\nversion = {version}\ndescription = \"the minutes kit\"\nprocesses = [\"processes/work.toml\"]\nprograms = [\"bin/tool\"]\nskills = [\"skills/fix-ci\"]\n"),
    )
    .unwrap();
    fs::write(dir.join("processes/work.toml"), PROCESS).unwrap();
    fs::write(dir.join("bin/tool"), "#!/bin/sh\ntrue\n").unwrap();
    fs::write(dir.join("skills/fix-ci/SKILL.md"), "# fix ci\n").unwrap();
}

/// The tree's common compartment, which a kit's skills are installed into.
fn common(t: &tree::Tree) {
    fs::create_dir_all(t.root.join("common")).unwrap();
    fs::write(t.root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
}

/// `<config>/kit-indexes.toml` declaring the folder worker as `[index.<name>]`.
fn declare_folder_index(t: &tree::Tree, name: &str, index_dir: &Path) {
    let exe = tree::package_exe("cpt-kit-index-folder");
    let sha = cpt::audit::sha256_hex(&fs::read(&exe).unwrap());
    tree::write(
        &t.config,
        cpt::kit::index::CONFIG_FILE,
        &format!(
            "[index.{name}]\ncommand = [{:?}]\nsha256 = \"{sha}\"\nenv = {{ CPT_INDEX_DIR = {:?} }}\n",
            exe.display().to_string(),
            index_dir.display().to_string()
        ),
    );
}

fn person(t: &tree::Tree, args: &[&str]) -> (bool, Value, String) {
    let grant = tree::console_grant(&t.state, &t.root);
    let o = t.cpt("").env("CPT_CONSOLE_GRANT", grant).args(args).output().unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.success(), serde_json::from_str(&stdout).unwrap_or(json!({"raw": stdout})), String::from_utf8_lossy(&o.stderr).into_owned())
}

/// A program (no console grant): only a live rule may decide for it.
fn program(t: &tree::Tree, args: &[&str]) -> (bool, Value, String) {
    let o = t.cpt("").args(args).output().unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.success(), serde_json::from_str(&stdout).unwrap_or(json!({"raw": stdout})), String::from_utf8_lossy(&o.stderr).into_owned())
}

/// Publish the kit folder, then fetch and install it: the installed kit's home should carry
/// where it came from.
fn install_from_index(t: &tree::Tree, index: &str, version: u32) {
    common(t);
    let dir = t.base.join(format!("kit-v{version}"));
    kit_folder(&dir, version);
    let (ok, _, err) = person(t, &["kit", "publish", dir.to_str().unwrap(), "--to", index]);
    assert!(ok, "publish v{version}: {err}");
    let (ok, f, err) = person(t, &["kit", "fetch", index, &format!("meeting-minutes@{version}")]);
    assert!(ok, "fetch v{version}: {err}");
    let path = f["path"].as_str().unwrap().to_owned();
    let (ok, _, err) = person(t, &["kit", "install", &path]);
    assert!(ok, "install v{version}: {err}");
}

#[test]
fn install_records_where_the_kit_came_from() {
    let t = tree::Tree::new();
    let index_dir = t.base.join("index");
    declare_folder_index(&t, "company", &index_dir);
    install_from_index(&t, "company", 1);

    let origin: Value = serde_json::from_slice(&fs::read(t.config.join("kits/meeting-minutes/origin.json")).unwrap()).unwrap();
    assert_eq!(origin["schema"], "cpt.kit-origin/1");
    assert_eq!(origin["index"], "company");
    assert_eq!(origin["name"], "meeting-minutes");
    assert_eq!(origin["version"], 1);
    assert_eq!(origin["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn an_upgrade_without_a_dir_fetches_the_newest_from_the_origin_index() {
    let t = tree::Tree::new();
    let index_dir = t.base.join("index");
    declare_folder_index(&t, "company", &index_dir);
    install_from_index(&t, "company", 1);
    // Version 2 appears in the index.
    let v2 = t.base.join("kit-v2");
    kit_folder(&v2, 2);
    let (ok, _, err) = person(&t, &["kit", "publish", v2.to_str().unwrap(), "--to", "company"]);
    assert!(ok, "{err}");

    let (ok, v, err) = person(&t, &["kit", "upgrade", "meeting-minutes"]);
    assert!(ok, "{err} {v}");
    assert_eq!(v["schema"], "cpt.kit-upgrade/1");
    assert_eq!(v["from"], 1, "{v}");
    assert_eq!(v["to"], 2, "{v}");
    // The home now speaks of version 2, and the origin followed the new artifact.
    let home = fs::read_to_string(t.config.join("kits/meeting-minutes/kit.toml")).unwrap();
    assert!(home.contains("version = 2"), "{home}");
    let origin: Value = serde_json::from_slice(&fs::read(t.config.join("kits/meeting-minutes/origin.json")).unwrap()).unwrap();
    assert_eq!(origin["version"], 2);
    // The fetch and the upgrade are both in the audit log.
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default();
    assert!(log.contains("\"event\":\"fetch\"") && log.contains("\"event\":\"upgrade\""), "{log}");
}

#[test]
fn an_upgrade_without_a_dir_reports_current_when_nothing_is_newer() {
    let t = tree::Tree::new();
    let index_dir = t.base.join("index");
    declare_folder_index(&t, "company", &index_dir);
    install_from_index(&t, "company", 1);

    let (ok, v, err) = person(&t, &["kit", "upgrade", "meeting-minutes"]);
    assert!(ok, "{err} {v}");
    assert_eq!(v["current"], true, "{v}");
    assert_eq!(v["version"], 1, "{v}");
}

#[test]
fn an_upgrade_without_a_dir_needs_the_origin() {
    let t = tree::Tree::new();
    common(&t);
    // Installed from a plain folder: no index is recorded.
    let dir = t.base.join("kit");
    kit_folder(&dir, 1);
    let (ok, _, err) = person(&t, &["kit", "install", dir.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(!t.config.join("kits/meeting-minutes/origin.json").exists());

    let (ok, _, err) = person(&t, &["kit", "upgrade", "meeting-minutes"]);
    assert!(!ok, "{err}");
    assert!(err.contains("cpt kit upgrade meeting-minutes <dir>"), "{err}");
}

#[test]
fn a_rule_naming_the_kit_upgrades_it_but_a_bare_update_rule_does_not() {
    let t = tree::Tree::new();
    let index_dir = t.base.join("index");
    declare_folder_index(&t, "company", &index_dir);
    install_from_index(&t, "company", 1);
    let v2 = t.base.join("kit-v2");
    kit_folder(&v2, 2);
    let (ok, _, err) = person(&t, &["kit", "publish", v2.to_str().unwrap(), "--to", "company"]);
    assert!(ok, "{err}");

    // Installing the kit changed the operator's files: no program upgrades until the person looks.
    let (ok, _, err) = program(&t, &["kit", "upgrade", "meeting-minutes"]);
    assert!(!ok && err.contains("cpt ext accept"), "{err}");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    // A bare update rule: update is opt-in, so it delegates nothing.
    tree::write(&t.config, "autonomy.toml", "owner = \"P\"\n[[rule]]\ndecision = \"update\"\nmode = \"live\"\n");
    let (ok, _, err) = program(&t, &["kit", "upgrade", "meeting-minutes"]);
    assert!(!ok, "a bare update rule must not delegate a kit's upgrade: {err}");

    // Naming the kit, the rule decides.
    tree::write(&t.config, "autonomy.toml", "owner = \"P\"\n[[rule]]\ndecision = \"update\"\nmode = \"live\"\nwhat = [\"meeting-minutes\"]\n");
    let (ok, v, err) = program(&t, &["kit", "upgrade", "meeting-minutes"]);
    assert!(ok, "{err} {v}");
    assert_eq!(v["to"], 2, "{v}");
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default();
    assert!(log.contains("policy:r-"), "the rule's decision is in the audit log: {log}");
}

#[test]
fn an_origin_record_does_not_travel_in_a_pack() {
    let t = tree::Tree::new();
    let dir = t.base.join("kit");
    kit_folder(&dir, 1);
    // cpt's own record lying in a kit folder, as an installed kit's home carries it.
    fs::write(dir.join("origin.json"), "{}").unwrap();
    let (ok, v, err) = person(&t, &["kit", "pack", dir.to_str().unwrap()]);
    assert!(ok, "{err} {v}");
    let artifact = t.state.join("kit-packs").join(v["sha256"].as_str().unwrap());
    assert!(!artifact.join("origin.json").exists(), "origin.json is cpt's own record, not the kit's");
}
