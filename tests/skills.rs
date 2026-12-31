//! Skills are knowledge an agent loads by itself: common's for every compartment, a
//! compartment's for itself, each for every agent or for one. Sessions improve them at their
//! source; the copies in the agent's folder are cpt's.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

struct Tree {
    _t: tree::Tree,
    root: PathBuf,
    agents: PathBuf,
}

fn tree() -> Tree {
    let t = tree::Tree::named("work");
    t.label("common", "common", "").label("a", "company-a", "").write("a/to-b/price.md", "A's prices");
    t.label("b", "company-b", "allow = [\"claude\", \"codex\", \"grok\", \"cursor\"]\n")
        .write(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
    let t = Tree { root: t.root.clone(), agents: t.state.join("agents"), _t: t };
    t.skill("common/knowledge/skills/fix-ci", "Fix CI (common).");
    t
}

impl Tree {
    fn w(&self, rel: &str, text: &str) {
        tree::write(&self.root, rel, text);
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn skill(&self, rel: &str, text: &str) {
        self.w(&format!("{rel}/SKILL.md"), text);
        tree::program(&self.p(&format!("{rel}/scripts/run.sh")), "#!/bin/sh\necho ok\n");
    }
    fn plan(&self, llm: &str) -> Result<run::Plan, cpt::CptError> {
        let c = connect::Connections::default();
        let cwd = self.p("b");
        let home = self.root.parent().unwrap().join("home");
        run::plan(&run::Input {
            role: None,
            cwd: &cwd,
            cpt_exe: Path::new("/bin/cpt"),
            home: &home,
            today: "2026-12-08",
            run_id: "run-1",
            connections: &c,
            llm: Some(llm),
            model: None,
            effort: None,
            pass_env: &[],
            agents: &self.agents,
            config_dir: Path::new("/config"),
        })
    }
    fn placed(&self, llm: &str) -> run::Plan {
        let p = self.plan(llm).unwrap();
        skills::place(&p.skills, &p.agent_home, &p.skill_dirs, &p.dir).unwrap();
        p
    }
    /// One tool call through the hook as B in session `sid`; `Some(reason)` if denied.
    fn call(&self, sid: &str, run: Option<&str>, home: Option<&Path>, tool: &str, file: &Path) -> Option<String> {
        let payload = json!({ "cwd": self.p("b"), "session_id": sid, "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": { "file_path": file } });
        let env = hook::HookEnv { session: Some("company-b"), run, agent_home: home, ..Default::default() };
        test_hook::pre_tool_use(&payload.to_string(), &env).map(|o| cpt::adapter::claude_denied_reason(&o).unwrap_or(o))
    }
}

#[test]
fn a_common_skill_reaches_every_agent_that_loads_skills_with_its_scripts_runnable() {
    let t = tree();
    for llm in ["claude", "codex", "grok"] {
        let p = t.placed(llm);
        assert_eq!(p.skill_dirs, ["skills/"], "{llm}");
        assert!(p.notes.iter().any(|n| n.contains("common/fix-ci")), "{:?}", p.notes);
        let copy = p.agent_home.join("skills/fix-ci");
        assert_eq!(fs::read_to_string(copy.join("SKILL.md")).unwrap(), "Fix CI (common).");
        assert_eq!(fs::metadata(copy.join("scripts/run.sh")).unwrap().permissions().mode() & 0o111, 0o111);
    }
}

#[test]
fn the_nearer_level_replaces_a_skill_and_an_agents_own_folder_is_only_its() {
    let t = tree();
    t.skill("common/knowledge/skills-codex/review", "Review (common, codex).");
    t.skill("b/knowledge/skills/fix-ci", "Fix CI (B).");
    t.skill("b/knowledge/skills-claude/draft", "Draft (B, claude).");
    let names = |p: &run::Plan| p.skills.iter().map(|s| format!("{}/{}", s.from, s.name)).collect::<Vec<_>>();
    let claude = t.placed("claude");
    assert_eq!(names(&claude), ["company-b/draft", "company-b/fix-ci"]);
    assert!(claude.notes.iter().any(|n| n.contains("company-b/fix-ci replaces common's")), "{:?}", claude.notes);
    assert_eq!(fs::read_to_string(claude.agent_home.join("skills/fix-ci/SKILL.md")).unwrap(), "Fix CI (B).");
    let codex = t.placed("codex");
    assert_eq!(names(&codex), ["company-b/fix-ci", "common/review"]);
}

#[test]
fn an_agent_that_loads_no_skills_gets_none_and_is_told() {
    let t = tree();
    let cursor = t.placed("cursor");
    assert!(cursor.skills.is_empty() && cursor.skill_dirs.is_empty());
    assert!(cursor.notes.iter().any(|n| n.contains("loads no skills cpt can give")), "{:?}", cursor.notes);
    assert!(!cursor.agent_home.join("skills").exists());
}

#[test]
fn a_session_improves_a_skill_at_its_source_never_in_the_agents_copy() {
    let t = tree();
    let p = t.placed("claude");
    let Value::Object(m) = json!({ "protected": p.protected }) else { panic!() };
    life::start_with(&t.root, &CompartmentId::new("company-b").unwrap(), "run-s", "claude", 0, m).unwrap();
    let home = Some(p.agent_home.as_path());
    let no = t.call("s", Some("run-s"), home, "Write", &p.agent_home.join("skills/fix-ci/SKILL.md")).expect("the copy is cpt's");
    assert!(no.contains("the agent's settings"), "{no}");
    assert!(t.call("s", Some("run-s"), home, "Write", &p.agent_home.join("skills/new/SKILL.md")).is_some(), "no new skill there either");
    assert_eq!(t.call("s", Some("run-s"), home, "Write", &t.p("b/knowledge/skills/new/SKILL.md")), None, "its own source");
    assert!(t.call("s", Some("run-s"), home, "Write", &t.p("common/knowledge/skills/fix-ci/SKILL.md")).is_some(), "common is not B's");
}

#[test]
fn a_compartments_skill_carries_what_it_was_written_from_into_the_next_session() {
    let t = tree();
    assert_eq!(t.call("s1", None, None, "Read", &t.p("a/to-b/price.md")), None);
    assert_eq!(t.call("s1", None, None, "Write", &t.p("b/knowledge/skills/quote/SKILL.md")), None);
    t.w("b/knowledge/skills/quote/SKILL.md", "quote with A's prices");
    let start = json!({ "cwd": t.p("b"), "session_id": "s2", "hook_event_name": "SessionStart" });
    assert_eq!(test_hook::pre_tool_use(&start.to_string(), &hook::HookEnv { session: Some("company-b"), ..Default::default() }), None);
    assert_eq!(t.call("s2", None, None, "Write", &t.p("b/out.md")), None);
    let last = audit::read(&t.root, None, Some(1)).unwrap().remove(0);
    assert_eq!(last["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]));
}

#[test]
fn a_skill_becomes_common_by_promotion_unless_it_carries_another_compartments_information() {
    let t = tree();
    let state = t.root.parent().unwrap().join("state");
    t.skill("b/knowledge/skills/draft", "Draft.");
    let v = knowledge::promote(
        &t.root,
        &state,
        &t.root.parent().unwrap().join("config"),
        &CompartmentId::new("company-b").unwrap(),
        "skills/draft",
        None,
        "person:me",
    )
    .unwrap();
    assert_eq!(v["files"], 2);
    assert_eq!(fs::read_to_string(t.p("common/knowledge/skills/draft/SKILL.md")).unwrap(), "Draft.");

    assert_eq!(t.call("s1", None, None, "Read", &t.p("a/to-b/price.md")), None);
    assert_eq!(t.call("s1", None, None, "Write", &t.p("b/knowledge/skills/quote/SKILL.md")), None);
    t.skill("b/knowledge/skills/quote", "quote with A's prices");
    let e = knowledge::promote(
        &t.root,
        &state,
        &t.root.parent().unwrap().join("config"),
        &CompartmentId::new("company-b").unwrap(),
        "skills/quote",
        None,
        "person:me",
    )
    .unwrap_err();
    assert!(e.message.contains("never becomes common"), "{e}");
    assert!(!t.p("common/knowledge/skills/quote").exists());
}

#[test]
fn a_link_out_of_a_compartments_knowledge_is_never_proposed_or_promoted() {
    let t = tree();
    let state = t.root.parent().unwrap().join("state");
    let config = t.root.parent().unwrap().join("config");
    let b = CompartmentId::new("company-b").unwrap();
    // company-b's knowledge links to company-a's folder: its notes are not b's to give.
    t.w("a/knowledge/skills/secret/SKILL.md", "A's internal method.");
    fs::create_dir_all(t.p("b/knowledge")).unwrap();
    std::os::unix::fs::symlink(t.p("a/knowledge/skills"), t.p("b/knowledge/from-a")).unwrap();
    std::os::unix::fs::symlink(t.p("a/to-b/price.md"), t.p("b/knowledge/price.md")).unwrap();
    for note in ["from-a/secret", "price.md"] {
        let e = knowledge::promote(&t.root, &state, &config, &b, note, None, "person:me").unwrap_err();
        assert!(e.message.contains("is a link"), "{note}: {e}");
        let e = knowledge::propose(&t.root, &state, &b, note, "useful", "person:me", 0).unwrap_err();
        assert!(e.contains("is a link"), "{note}: {e}");
    }
    assert!(!t.p("common/knowledge/from-a").exists() && !t.p("common/knowledge/price.md").exists());
}

#[test]
fn a_common_skill_that_holds_a_compartments_information_stops_the_launch() {
    let t = tree();
    audit::append(
        &t.root,
        &json!({ "tool": "Write", "access": "write", "allowed": true, "path": t.p("common/knowledge/skills/fix-ci/SKILL.md"),
        "derived_from": [{ "agreement": "nda-ab", "owner": "company-a" }] }),
    )
    .unwrap();
    let Err(e) = t.plan("claude") else { panic!("refused") };
    assert!(e.message.contains("not shared through common"), "{e}");
}

#[test]
fn what_cpt_did_not_put_in_the_agents_skills_folder_stops_the_launch_and_is_not_deleted() {
    let t = tree();
    let p = t.plan("claude").unwrap();
    fs::create_dir_all(p.agent_home.join("skills/mine")).unwrap();
    fs::write(p.agent_home.join("skills/mine/SKILL.md"), "mine").unwrap();
    let e = skills::place(&p.skills, &p.agent_home, &p.skill_dirs, &p.dir).unwrap_err();
    assert!(e.contains("mine") && e.contains("knowledge/skills"), "{e}");
    assert!(p.agent_home.join("skills/mine/SKILL.md").exists());
}

#[test]
fn a_removed_skill_leaves_the_agents_folder_at_the_next_launch() {
    let t = tree();
    let p = t.placed("claude");
    fs::remove_dir_all(t.p("common/knowledge/skills/fix-ci")).unwrap();
    t.placed("claude");
    assert!(!p.agent_home.join("skills/fix-ci").exists());
}

#[test]
fn a_link_in_a_skill_stops_the_launch() {
    let t = tree();
    std::os::unix::fs::symlink("/etc/hosts", t.p("common/knowledge/skills/fix-ci/hosts")).unwrap();
    let Err(e) = t.plan("claude") else { panic!("refused") };
    assert!(e.message.contains("is a link inside a skill"), "{e}");
    let t = tree();
    fs::create_dir_all(t.p("b/knowledge/skills")).unwrap();
    std::os::unix::fs::symlink(t.p("common/knowledge/skills/fix-ci"), t.p("b/knowledge/skills/alias")).unwrap();
    let Err(e) = t.plan("claude") else { panic!("refused") };
    assert!(e.message.contains("is a link"), "{e}");
}

#[test]
fn an_adapter_names_skills_folders_only_inside_its_own_folder() {
    let mut d = adapter::for_agent(connect::Agent::Builtin("claude")).unwrap().describe();
    d.name = "my-agent".into();
    d.home_suffix = ".my-agent".into();
    d.program_var = "CPT_MY_AGENT".into();
    adapter::check_describe(&d, false).unwrap();
    for bad in ["../skills/", "/etc/skills", "", "a/*/b"] {
        d.skills = vec![bad.into()];
        assert!(adapter::check_describe(&d, false).is_err(), "{bad}");
    }
    // The memory it names for backups, the same.
    d.skills = Vec::new();
    for bad in ["../projects/", "/etc/passwd", "", "projects/*/x"] {
        d.memory = vec![bad.into()];
        assert!(adapter::check_describe(&d, false).unwrap_err().contains("memory"), "{bad}");
    }
}

#[test]
fn a_role_narrows_the_skills_its_sessions_get_and_never_widens_them() {
    let t = tree();
    t.skill("b/knowledge/skills/draft", "Draft.");
    t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\n[role.reviewer]\nskills = [\"fix-ci\", \"gone\"]\n");
    let c = connect::Connections::default();
    let (cwd, home) = (t.p("b"), t.root.parent().unwrap().join("home"));
    let p = run::plan(&run::Input {
        role: Some("reviewer"),
        cwd: &cwd,
        cpt_exe: Path::new("/bin/cpt"),
        home: &home,
        today: "2026-12-08",
        run_id: "run-1",
        connections: &c,
        llm: Some("claude"),
        model: None,
        effort: None,
        pass_env: &[],
        agents: &t.agents,
        config_dir: Path::new("/config"),
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(p.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["fix-ci"]);
    assert!(p.notes.iter().any(|n| n.contains("names 'gone'")), "{:?}", p.notes);

    let old = "compartment = \"company-b\"\n[role.reviewer]\nskills = [\"fix-ci\"]\n";
    assert_eq!(label::widens(old, "compartment = \"company-b\"\n[role.reviewer]\nskills = []\n"), None, "fewer skills narrows");
    assert_eq!(label::widens(old, "compartment = \"company-b\"\n[role.reviewer]\nskills = [\"fix-ci\", \"draft\"]\n").as_deref(), Some("role.reviewer"));
    assert_eq!(label::widens(old, "compartment = \"company-b\"\n[role.reviewer]\n").as_deref(), Some("role.reviewer"), "absent is all of them");
}

#[test]
fn a_kit_brings_skills_to_common_and_never_overwrites_one() {
    let t = tree();
    let base = t.root.parent().unwrap().to_path_buf();
    let (kit, config) = (base.join("kit"), base.join("config"));
    let wk = |rel: &str, text: &str| {
        let p = kit.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    wk("kit.toml", "schema = \"cpt.kit/1\"\nname = \"ci\"\nversion = 1\nskills = [\"skills/triage\", \"skills-codex/review\"]\n");
    wk("skills/triage/SKILL.md", "Triage.");
    wk("skills/triage/refs/a.md", "a");
    wk("skills-codex/review/SKILL.md", "Review.");
    let v = kit::install(Some(&t.root), &config, &kit, "person:me").unwrap();
    assert_eq!(v["installed"]["skills"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read_to_string(t.p("common/knowledge/skills/triage/refs/a.md")).unwrap(), "a");
    let names = |llm: &str| t.plan(llm).unwrap().skills.into_iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names("claude"), ["fix-ci", "triage"]);
    assert_eq!(names("codex"), ["fix-ci", "review", "triage"]);

    kit::install(Some(&t.root), &config, &kit, "person:me").expect("the same skill again");
    wk("skills/triage/SKILL.md", "Triage, changed.");
    let e = kit::install(Some(&t.root), &config, &kit, "person:me").unwrap_err();
    assert!(e.contains("does not overwrite a skill"), "{e}");
    assert_eq!(fs::read_to_string(t.p("common/knowledge/skills/triage/SKILL.md")).unwrap(), "Triage.");

    wk("kit.toml", "schema = \"cpt.kit/1\"\nname = \"ci\"\nversion = 2\nskills = [\"../elsewhere\"]\n");
    assert!(kit::load(&kit).unwrap_err().contains("skills/<name>"));
}

#[path = "support/hook.rs"]
mod test_hook;

#[test]
fn generated_skills_are_isolated_without_trusting_unmanaged_entries() {
    let t = tree();
    let p = t.placed("codex");
    let root = p.agent_home.join("skills");
    let generated = root.join(".system");
    for content in ["first", "second"] {
        fs::create_dir(&generated).unwrap();
        fs::write(generated.join("SKILL.md"), content).unwrap();
        let retained = skills::place_for_launch(&p).unwrap();
        assert_eq!(retained.len(), 1);
        assert!(!generated.exists());
        assert!(!retained[0].starts_with(&root));
        assert_eq!(fs::read_to_string(retained[0].join("SKILL.md")).unwrap(), content);
    }
    fs::create_dir(&generated).unwrap();
    std::thread::scope(|s| {
        let jobs = [0, 1].map(|_| s.spawn(|| skills::place_for_launch(&p).unwrap()));
        assert_eq!(jobs.into_iter().map(|j| j.join().unwrap().len()).sum::<usize>(), 1);
    });
    std::os::unix::fs::symlink(&p.dir, &generated).unwrap();
    assert!(skills::place_for_launch(&p).is_err());
    assert!(generated.is_symlink());
    fs::remove_file(&generated).unwrap();
    fs::create_dir(root.join("unknown")).unwrap();
    assert!(skills::place_for_launch(&p).is_err());
    assert!(root.join("unknown").exists());
}

#[test]
fn retained_usage_is_scoped_link_safe_and_warns_at_the_budget() {
    let t = tree();
    let plan = t.placed("codex");
    let home = &plan.agent_home;
    let retained = home.join(".cpt-retained-test");
    fs::create_dir(&retained).unwrap();
    fs::write(home.join("unrelated"), "not counted").unwrap();
    fs::write(retained.join("one"), "1234").unwrap();
    let usage = skills::retained(home);
    assert_eq!((usage.directories, usage.bytes, usage.warning()), (1, 4, false));
    std::os::unix::fs::symlink(home, retained.join("link")).unwrap();
    let usage = skills::retained(home);
    assert!(usage.incomplete && usage.warning());
    assert_eq!(usage.bytes, 4);
    fs::remove_file(retained.join("link")).unwrap();
    fs::File::create(retained.join("big")).unwrap().set_len(32 << 20).unwrap();
    let usage = skills::retained(home);
    assert!(usage.warning() && !usage.incomplete);
    assert_eq!(usage.bytes, (32 << 20) + 4);
    let quick = skills::retained_for_warning(home);
    assert!(quick.warning() && quick.incomplete && quick.bytes <= usage.bytes);
}
