#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use serde_json::Value;
use std::fs;
use tree::Tree;
const LINK: &[&str] = &["agreement", "link", "client", "office", "billing", "2099-12-31"];

fn setup() -> Tree {
    let t = Tree::new();
    t.labels(&[("client", ""), ("office", ""), ("elsewhere", "")]);
    fs::create_dir_all(t.root.join("client/share")).unwrap();
    t
}
fn preview(t: &Tree) -> String {
    let out = t.cpt("").args(LINK).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    schema::validate(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.agreement-link-1.schema.json"), &v);
    assert_eq!(v["path"], "share/office");
    assert_eq!(v["backup"], false);
    v["plan_sha256"].as_str().unwrap().to_string()
}
fn rule(t: &Tree, hash: &str) {
    fs::write(
        t.config.join("autonomy.toml"),
        format!("owner='person:test'\n[[rule]]\ndecision='agreement'\ncompartment='client'\nmode='live'\nwhat=['{hash}']\n"),
    )
    .unwrap();
}
#[test]
fn only_the_exact_delegated_link_can_publish_once() {
    let t = setup();
    let pin = preview(&t);
    let path = t.root.join(cpt::AGREEMENTS_FILE);
    let apply = || t.cpt("").args(LINK).args(["--apply", &pin]).output().unwrap();
    assert!(!apply().status.success());
    rule(&t, "*");
    assert!(!apply().status.success());
    rule(&t, &"0".repeat(64));
    assert!(!apply().status.success());
    rule(&t, &pin);
    assert!(!t.cpt("").args(LINK).args(["--apply", &pin]).env("CPT_SESSION", "client").output().unwrap().status.success());
    assert!(!path.exists());
    let other = t.cpt("").args(LINK).args(["--apply", &pin]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let first = apply();
    let second = other.wait_with_output().unwrap();
    assert_ne!(first.status.success(), second.status.success(), "{first:?} {second:?}");
    let links = cpt::agreement::load(&t.root).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].backup, Some(false));
    assert!(!t.root.join("client/share/office").exists());
}
#[test]
fn stale_or_overlapping_links_cannot_adopt_existing_data() {
    let t = setup();
    let pin = preview(&t);
    rule(&t, &pin);
    let path = t.root.join(cpt::AGREEMENTS_FILE);
    let original = "[[agreement]]\nid='other'\nowner='elsewhere'\nreader='office'\npath='folder'\n";
    fs::write(&path, original).unwrap();
    assert!(!t.cpt("").args(LINK).args(["--apply", &pin]).output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_ne!(preview(&t), pin);
    fs::write(&path, original.replace("elsewhere", "client").replace("folder", "share")).unwrap();
    assert!(!t.cpt("").args(LINK).output().unwrap().status.success());
    fs::write(&path, original).unwrap();
    t.write("client/share/office/already.txt", "existing");
    assert!(!t.cpt("").args(LINK).output().unwrap().status.success());
}

#[test]
fn endpoint_expiry_and_label_changes_invalidate_pins() {
    let t = setup();
    let pin = preview(&t);
    rule(&t, &pin);
    t.label("office", "office", "# changed\n");
    assert!(!t.cpt("").args(LINK).args(["--apply", &pin]).output().unwrap().status.success());
    t.label("office", "office", "until='2099-01-01'\n");
    assert!(!t.cpt("").args(LINK).output().unwrap().status.success());
    t.label("office", "office", "personal=true\n");
    assert!(!t.cpt("").args(LINK).output().unwrap().status.success());
    assert!(!t.root.join(cpt::AGREEMENTS_FILE).exists());
}

#[cfg(unix)]
#[test]
fn a_symlink_cannot_supply_a_share_folder_or_agreement_file() {
    let t = setup();
    let path = t.root.join(cpt::AGREEMENTS_FILE);
    std::os::unix::fs::symlink(t.root.join("office"), t.root.join("client/share/office")).unwrap();
    assert!(!t.cpt("").args(LINK).output().unwrap().status.success());
    let other = setup();
    t.write(cpt::AGREEMENTS_FILE, "");
    std::os::unix::fs::symlink(path, other.root.join(cpt::AGREEMENTS_FILE)).unwrap();
    assert!(!other.cpt("").args(LINK).output().unwrap().status.success());
}
