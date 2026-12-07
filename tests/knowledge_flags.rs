//! Knowledge flags: a session reports knowledge it found wrong, stale or missing; cpt puts
//! the flag in the compartment's inbox (sessions do not write there), with the session's
//! tags, and the compartment's drop source opens its curator's work.
use cpt::*;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

struct T {
    _t: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

const TAKES_FLAGS: &str = "[intake.flags]\nkind = \"drop\"\n[recipe.curate]\non = [\"flags\"]\ngoal = \"Curate knowledge from {path}\"\nartifact = [\"work/curate/{sid}.md\"]\n";

fn tree(b_label: &str) -> T {
    std::env::set_var("CPT_CONFIG_DIR", std::env::temp_dir().join("cpt-test-no-config"));
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let root = base.join("work");
    let w = |rel: &str, text: &str| {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    w(ROOT_FILE, "");
    w("a/.label.toml", "compartment = \"company-a\"\n");
    w("a/to-b/price.md", "A's prices");
    w("b/.label.toml", &format!("compartment = \"company-b\"\nallow = [\"claude\"]\n{b_label}"));
    w("b/knowledge/skills/fix-ci/SKILL.md", "Fix CI.");
    w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
    T { root, state: base.join("state"), _t: t }
}

fn b() -> CompartmentId {
    CompartmentId::new("company-b").unwrap()
}

#[test]
fn a_flag_lands_in_the_inbox_with_what_the_session_read_and_opens_the_curators_work() {
    let t = tree(TAKES_FLAGS);
    life::start_with(&t.root, &b(), "run-f", "claude", 0, serde_json::Map::new()).unwrap();
    let read = json!({ "cwd": t.root.join("b"), "session_id": "s", "hook_event_name": "PreToolUse", "tool_name": "Read",
                       "tool_input": { "file_path": t.root.join("a/to-b/price.md") } });
    assert_eq!(hook::claude(&read.to_string(), &hook::HookEnv { session: Some("company-b"), run: Some("run-f"), ..Default::default() }), None);

    let said = knowledge::flag(&t.root, &b(), "run-f", "skills/fix-ci", "stale", "the column is now arr_usd", Some("use arr_usd"), None, 1_000).unwrap();
    assert!(said.contains("curator"), "{said}");
    let files: Vec<_> = fs::read_dir(t.root.join("b/inbox/flags")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(files.len(), 1);
    let text = fs::read_to_string(&files[0]).unwrap();
    assert!(text.starts_with("---\ntarget: skills/fix-ci\nkind: stale\n") && text.contains("## Suggestion\n\nuse arr_usd"), "{text}");
    let last = audit::read(&t.root, None, Some(1)).unwrap().remove(0);
    assert_eq!(last["tool"], "cpt flag_knowledge");
    assert_eq!(last["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]), "a flag may repeat what the session read");

    let ctx = intake::Ctx { root: &t.root, state: &t.state, now: 1_001, force: false };
    struct None_;
    impl intake::Reader for None_ {
        fn read(&self, _: &intake::Compartment, _: &intake::Source) -> Result<serde_json::Value, String> {
            Err("no reads".into())
        }
    }
    let o = intake::poll(&ctx, None, &None_).unwrap();
    assert!(o.iter().any(|o| o.source == "flags" && o.landed == 1), "{o:?}");
    let works: Vec<_> = work::load(&t.root, &b()).unwrap().into_values().collect();
    assert!(works[0].goal.starts_with("Curate knowledge from inbox/flags/"), "{}", works[0].goal);
}

#[test]
fn a_compartment_that_takes_no_flags_refuses_them_and_bad_flags_are_refused() {
    let t = tree("");
    let e = knowledge::flag(&t.root, &b(), "run-f", "skills/fix-ci", "wrong", "x", None, None, 1).unwrap_err();
    assert!(e.contains("takes no knowledge flags"), "{e}");
    assert!(!t.root.join("b/inbox/flags").exists());

    let t = tree(TAKES_FLAGS);
    assert!(knowledge::flag(&t.root, &b(), "r", "skills/fix-ci", "boring", "x", None, None, 1).is_err(), "kind");
    assert!(knowledge::flag(&t.root, &b(), "r", "../a/to-b/price.md", "wrong", "x", None, None, 1).is_err(), "target");
    assert!(knowledge::flag(&t.root, &b(), "r", "skills/fix-ci", "wrong", "", None, None, 1).is_err(), "what");
    assert!(knowledge::flag(&t.root, &b(), "r", "skills/fix-ci", "wrong", "x", None, Some("abc"), 1).is_err(), "sha256");
    knowledge::flag(&t.root, &b(), "r", "missing", "missing", "no note on ARR", None, None, 1).unwrap();
    knowledge::flag(&t.root, &b(), "r", "missing", "missing", "no note on churn", None, None, 1).unwrap();
    assert_eq!(fs::read_dir(t.root.join("b/inbox/flags")).unwrap().count(), 2, "two flags in one second do not overwrite each other");
}

#[test]
fn the_knowledge_factory_kit_installs_its_curator_skill_and_its_label_request_is_a_valid_label() {
    let t = tree("");
    fs::create_dir_all(t.root.join("common")).unwrap();
    fs::write(t.root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
    let kit_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/knowledge-factory");
    let (k, _) = kit::load(&kit_dir).unwrap();
    let config = t.root.parent().unwrap().join("config");
    kit::install(Some(&t.root), &config, &kit_dir, "person:me").unwrap();
    assert!(t.root.join("common/knowledge/skills/curator/SKILL.md").is_file());

    let request = k.request.label.expect("the kit asks for the flags source, the recipe and the roles");
    let text = format!("compartment = \"company-b\"\nallow = [\"claude\"]\n{request}");
    let label = label::Label::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(label.recipe["curate"].run.as_deref(), Some("curator"));
    fs::write(t.root.join("b/.label.toml"), text).unwrap();
    knowledge::flag(&t.root, &b(), "r", "missing", "missing", "no note on ARR", None, None, 1).expect("the kit's label takes flags");
}
