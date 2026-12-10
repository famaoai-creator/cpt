//! A session may not change the settings its agent reads: the hooks, permissions and
//! plugins it runs under.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

fn tree() -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("work");
    let home = base.join("state/agents/company-b.codex");
    fs::create_dir_all(root.join("b")).unwrap();
    fs::create_dir_all(home.join("memories")).unwrap();
    fs::write(root.join(ROOT_FILE), "").unwrap();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"codex\"]\n").unwrap();
    fs::write(home.join("config.toml"), "# cpt's").unwrap();
    Tree { _tmp: tmp, root, home }
}

fn write(t: &Tree, run: &str, file: &Path) -> Option<String> {
    let payload =
        json!({ "cwd": t.root.join("b"), "session_id": "s", "hook_event_name": "PreToolUse", "tool_name": "Write", "tool_input": { "file_path": file } });
    let env = hook::HookEnv { session: Some("company-b"), run: Some(run), agent_home: Some(&t.home), ..Default::default() };
    hook::pre_tool_use(&payload.to_string(), &env).map(|o| hook::denied_reason(&o).unwrap_or(o))
}

#[test]
fn the_agents_settings_are_closed_to_its_session_and_its_memory_is_not() {
    let t = tree();
    let protected = vec![t.home.join("config.toml"), t.home.join("rules")];
    let start: Value = json!({ "protected": protected });
    let Value::Object(m) = start else { panic!() };
    life::start_with(&t.root, &CompartmentId::new("company-b").unwrap(), "run-p", "codex", 0, m).unwrap();
    let no = write(&t, "run-p", &t.home.join("config.toml")).expect("its settings");
    assert!(no.contains("the agent's settings"), "{no}");
    assert!(write(&t, "run-p", &t.home.join("rules/allow.rules")).is_some(), "a protected folder");
    assert_eq!(write(&t, "run-p", &t.home.join("memories/notes.md")), None, "its memory stays its own");
}

#[test]
fn cpt_run_protects_what_the_adapter_names_and_what_it_writes() {
    let t = tree();
    let c = connect::Connections::default();
    let cwd = t.root.join("b");
    let home = t.root.parent().unwrap().join("home");
    let agents = t.root.parent().unwrap().join("state/agents");
    let plan = run::plan(&run::Input {
        role: None,
        cwd: &cwd,
        cpt_exe: Path::new("/bin/cpt"),
        home: &home,
        today: "2026-12-06",
        run_id: "run-1",
        connections: &c,
        llm: Some("codex"),
        model: None,
        effort: None,
        pass_env: &[],
        agents: &agents,
        config_dir: Path::new("/config"),
    })
    .unwrap();
    for p in ["config.toml", "rules", "managed_config.toml"] {
        assert!(plan.protected.contains(&t.home.join(p)), "{p}: {:?}", plan.protected);
    }
    // The shell is held off them too, and off cpt's whole state folder (each launch's settings among it).
    let text = serde_json::to_string(&plan.settings).unwrap() + &plan.files.iter().map(|(_, s)| s.clone()).collect::<String>();
    assert!(text.contains(&t.home.join("config.toml").display().to_string()), "in the sandbox's read-only list");
    let private = plan.env.iter().find(|(k, _)| k == run::PRIVATE_ENV).unwrap().1.clone();
    assert!(private.lines().any(|l| Path::new(l) == agents.parent().unwrap()), "{private}");
}

#[test]
fn a_fingerprint_names_each_file_in_a_folder() {
    let t = tree();
    fs::create_dir_all(t.home.join("rules")).unwrap();
    fs::write(t.home.join("rules/a.rules"), "x").unwrap();
    let f = run::fingerprint(&[t.home.join("config.toml"), t.home.join("rules"), t.home.join("missing")]);
    assert_eq!(f.len(), 2);
    assert!(f.contains_key(&t.home.join("rules/a.rules").display().to_string()));
}
