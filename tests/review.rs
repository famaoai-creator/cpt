//! Holes the first review found, closed: what a session could do to reach another
//! compartment's information around the rules.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

struct Tree {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl Tree {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("work");
        let t = Tree { _tmp: tmp, base, root };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", "compartment = \"company-a\"\n");
        t.w("a/to-b/price.md", "A's prices");
        t.w("a/secret.md", "A's secret");
        t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\n\n[role.reader]\nwrite = []\nshell = false\n");
        t.w("c/.label.toml", "compartment = \"company-c\"\n");
        t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
        t
    }
    fn w(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn payload(&self, event: &str, run: &str, tool: &str, input: Value) -> String {
        json!({ "cwd": self.p("b"), "session_id": format!("c-{run}"), "hook_event_name": event, "tool_name": tool, "tool_input": input }).to_string()
    }
    fn call_as(&self, env: &hook::HookEnv, run: &str, tool: &str, input: Value) -> Option<String> {
        let out = test_hook::pre_tool_use(&self.payload("PreToolUse", run, tool, input), env)?;
        Some(cpt::adapter::claude_denied_reason(&out).unwrap_or(out))
    }
    fn call(&self, run: &str, tool: &str, input: Value) -> Option<String> {
        let env = hook::HookEnv { session: Some("company-b"), run: Some(run), ..Default::default() };
        self.call_as(&env, run, tool, input)
    }
    fn tags(&self, rel: &str) -> Vec<String> {
        origin::of_path(&self.root, &self.p(rel)).unwrap().into_iter().map(|s| s.agreement).collect()
    }
}

#[test]
fn a_shell_command_gives_the_session_the_tags_of_its_folder() {
    let t = Tree::new();
    // B read A's prices through the agreement and wrote a note: the note carries nda-ab.
    assert_eq!(t.call("r1", "Read", json!({ "file_path": t.p("a/to-b/price.md") })), None);
    assert_eq!(t.call("r1", "Write", json!({ "file_path": t.p("b/note.md"), "content": "x" })), None);
    assert_eq!(t.tags("b/note.md"), ["nda-ab"]);
    // A new session that reads nothing through the hook but runs a shell command (`cat
    // note.md`) writes what it likes: it carries nda-ab all the same.
    assert_eq!(t.call("r2", "Bash", json!({ "command": "cat note.md" })), None);
    assert_eq!(t.call("r2", "Write", json!({ "file_path": t.p("b/summary.md"), "content": "y" })), None);
    assert_eq!(t.tags("b/summary.md"), ["nda-ab"]);
}

#[test]
fn a_copy_by_the_shell_keeps_the_tags_of_what_it_copies() {
    let t = Tree::new();
    let state = t.base.join("state");
    assert_eq!(t.call("r1", "Read", json!({ "file_path": t.p("a/to-b/price.md") })), None);
    assert_eq!(t.call("r1", "Write", json!({ "file_path": t.p("b/note.md"), "content": "x" })), None);
    fs::write(t.p("b/note.md"), "the tagged words").unwrap();
    let b = CompartmentId::new("company-b").unwrap();
    // A session whose own tags are none (the person cleared them, say) copies the file.
    diff::baseline(&t.root, &state, "r3", &t.p("b")).unwrap();
    fs::copy(t.p("b/note.md"), t.p("b/.cpt/copy.md")).ok();
    fs::create_dir_all(t.p("b/.cpt")).unwrap();
    fs::copy(t.p("b/note.md"), t.p("b/.cpt/copy.md")).unwrap();
    fs::rename(t.p("b/note.md"), t.p("b/moved.md")).unwrap();
    let tagged = diff::settle(&t.root, &state, "r3", &b, &t.p("b"), "Bash", false).unwrap();
    assert_eq!(tagged.len(), 2, "{tagged:?}");
    assert_eq!(t.tags("b/moved.md"), ["nda-ab"]);
    assert_eq!(t.tags("b/.cpt/copy.md"), ["nda-ab"], "a folder named .cpt in a compartment is no hiding place");
}

/// A build leaves thousands of files that are empty or alike. What the earlier ones carry is
/// looked up once for each content: this takes a moment, not the product of the two counts.
#[test]
fn many_files_of_one_content_all_take_the_tags_of_the_one_that_had_them() {
    let t = Tree::new();
    let state = t.base.join("state");
    assert_eq!(t.call("r1", "Read", json!({ "file_path": t.p("a/to-b/price.md") })), None);
    assert_eq!(t.call("r1", "Write", json!({ "file_path": t.p("b/note.md"), "content": "x" })), None);
    fs::write(t.p("b/note.md"), "the tagged words").unwrap();
    fs::create_dir_all(t.p("b/old")).unwrap();
    for i in 0..400 {
        fs::write(t.p(&format!("b/old/{i}")), "the tagged words").unwrap();
        fs::write(t.p(&format!("b/old/{i}.empty")), "").unwrap();
    }
    let b = CompartmentId::new("company-b").unwrap();
    diff::baseline(&t.root, &state, "r4", &t.p("b")).unwrap();
    fs::create_dir_all(t.p("b/new")).unwrap();
    for i in 0..400 {
        fs::write(t.p(&format!("b/new/{i}")), "the tagged words").unwrap();
        fs::write(t.p(&format!("b/new/{i}.empty")), "").unwrap();
    }
    let tagged = diff::settle(&t.root, &state, "r4", &b, &t.p("b"), "Bash", false).unwrap();
    assert_eq!(tagged.len(), 400, "every copy, and none of the empty files");
    assert_eq!(t.tags("b/new/0"), ["nda-ab"]);
    assert_eq!(t.tags("b/new/399"), ["nda-ab"]);
    assert!(t.tags("b/new/0.empty").is_empty());
}

#[test]
fn a_search_above_the_tree_or_into_private_places_is_refused() {
    let t = Tree::new();
    let home = t.base.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    let private = vec![home.join(".claude")];
    let env = hook::HookEnv { session: Some("company-b"), run: Some("r1"), private: &private, ..Default::default() };
    let no = t.call_as(&env, "r1", "Grep", json!({ "pattern": "x", "path": t.base })).expect("above the tree");
    assert!(no.contains("whole managed tree"), "{no}");
    let no = t.call_as(&env, "r1", "Grep", json!({ "pattern": "x", "path": home })).expect("over ~/.claude");
    assert!(no.contains("closed to sessions"), "{no}");
    assert_eq!(t.call_as(&env, "r1", "Grep", json!({ "pattern": "x", "path": t.p("b") })), None, "its own folder");
    // An inner compartment a person named: B's search of its whole folder would reach it.
    t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\ninner = [\"for-d\"]\n");
    t.w("b/for-d/.label.toml", "compartment = \"company-d\"\n");
    let no = t.call_as(&env, "r1", "Grep", json!({ "pattern": "x", "path": t.p("b") })).expect("over company-d");
    assert!(no.contains("another compartment"), "{no}");
}

#[cfg(unix)]
#[test]
fn instructions_that_lead_to_another_compartment_stop_the_start() {
    let t = Tree::new();
    let b = CompartmentId::new("company-b").unwrap();
    t.w("b/CLAUDE.md", "Be brief.\n");
    assert!(hook::loaded_files(&t.root, &t.p("b"), Some(&b)).is_ok());
    // A link the shell can make, to a file it could not read.
    std::os::unix::fs::symlink(t.p("a/secret.md"), t.p("b/work/AGENTS.md")).ok();
    fs::create_dir_all(t.p("b/work")).unwrap();
    std::os::unix::fs::symlink(t.p("a/secret.md"), t.p("b/work/AGENTS.md")).unwrap();
    let err = hook::loaded_files(&t.root, &t.p("b"), Some(&b)).unwrap_err();
    assert!(err.contains("secret.md"), "{err}");
    fs::remove_file(t.p("b/work/AGENTS.md")).unwrap();
    // An import of one.
    t.w("b/CLAUDE.md", &format!("Be brief.\nSee @{}\n", t.p("a/secret.md").display()));
    assert!(hook::loaded_files(&t.root, &t.p("b"), Some(&b)).is_err());
    // An import in a code block is no import.
    t.w("b/CLAUDE.md", &format!("```\n@{}\n```\n", t.p("a/secret.md").display()));
    assert!(hook::loaded_files(&t.root, &t.p("b"), Some(&b)).is_ok());

    // At the start, the hook stops the session and marks it: its tool calls are refused.
    t.w("b/CLAUDE.md", &format!("@{}\n", t.p("a/secret.md").display()));
    let state = t.base.join("state");
    let env = hook::HookEnv { session: Some("company-b"), run: Some("r9"), state_dir: Some(&state), ..Default::default() };
    let out = hook::run(&adapter::builtin::claude::Claude, &t.payload("SessionStart", "r9", "", json!({})), &env, &t.p("b"));
    let v: Value = serde_json::from_str(out.stdout.as_deref().unwrap()).unwrap();
    assert_eq!(v["continue"], false, "{v}");
    let no = t.call_as(&env, "r9", "Read", json!({ "file_path": t.p("b/CLAUDE.md") })).expect("marked");
    assert!(no.contains("earlier check of this session failed"), "{no}");
}

#[test]
fn an_instruction_import_cpt_cannot_check_stops_the_start() {
    let t = Tree::new();
    let b = CompartmentId::new("company-b").unwrap();
    t.w("b/CLAUDE.md", "Be brief. See @notes/more.md\n");
    t.w("b/notes/more.md", "More.\n");
    assert!(hook::loaded_files(&t.root, &t.p("b"), Some(&b)).is_ok());
    // An import larger than cpt reads: its own imports would go unchecked.
    fs::write(t.p("b/notes/more.md"), "x".repeat(ext::MAX_CONFIG_TEXT + 1)).unwrap();
    let err = hook::loaded_files(&t.root, &t.p("b"), Some(&b)).unwrap_err();
    assert!(err.contains("more.md") && err.contains("refuses the start"), "{err}");
    assert!(err.contains("limit of 1048576 bytes") && err.contains("at most 1 MiB"), "{err}");
    // An import that is not UTF-8 (a picture) is read with what is not text replaced: the
    // start goes on, and an import written in it is still checked.
    fs::write(t.p("b/notes/more.md"), b"\x89PNG\xff\xfe\n").unwrap();
    assert!(hook::loaded_files(&t.root, &t.p("b"), Some(&b)).is_ok());
    let mut picture = b"\x89PNG\xff\n@".to_vec();
    picture.extend_from_slice(t.p("a/secret.md").to_string_lossy().as_bytes());
    fs::write(t.p("b/notes/more.md"), &picture).unwrap();
    let err = hook::loaded_files(&t.root, &t.p("b"), Some(&b)).unwrap_err();
    assert!(err.contains("secret.md"), "{err}");
    // So is an instruction file itself: one too large stops the start.
    fs::write(t.p("b/notes/more.md"), "More.\n").unwrap();
    fs::write(t.p("b/CLAUDE.md"), "x".repeat(ext::MAX_CONFIG_TEXT + 1)).unwrap();
    assert!(hook::loaded_files(&t.root, &t.p("b"), Some(&b)).is_err());
    // A picture in an instruction folder is no instruction text: the start goes on.
    t.w("b/CLAUDE.md", "Be brief.\n");
    fs::create_dir_all(t.p("b/.claude/skills/s")).unwrap();
    fs::write(t.p("b/.claude/skills/s/logo.png"), b"\x89PNG\xff\x00").unwrap();
    let files = hook::loaded_files(&t.root, &t.p("b"), Some(&b)).unwrap();
    assert!(files.iter().any(|f| f.ends_with("logo.png")), "{files:?}");
}

#[test]
fn the_launch_record_outweighs_the_session_variables() {
    let t = Tree::new();
    let b = CompartmentId::new("company-b").unwrap();
    let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
    life::start_with(&t.root, &b, "r5", "claude", child.id(), serde_json::Map::new()).unwrap();
    let root: &Path = &t.root;
    let liar = hook::HookEnv { session: Some("company-c"), run: Some("r5"), root: Some(root), ..Default::default() };
    let no = t.call_as(&liar, "r5", "Read", json!({ "file_path": t.p("c/x.md") })).expect("not its compartment");
    assert!(no.contains("was started for 'company-b'"), "{no}");
    let unknown = hook::HookEnv { session: Some("company-b"), run: Some("r-none"), root: Some(root), ..Default::default() };
    assert!(t.call_as(&unknown, "r-none", "Read", json!({ "file_path": t.p("b/x.md") })).is_some(), "no such launch");
    // The tree comes from the launch even when the session reports a folder outside it.
    let honest = hook::HookEnv { session: Some("company-b"), run: Some("r5"), root: Some(root), ..Default::default() };
    life::stop(&t.root, "r5", "enough", "test").unwrap();
    child.wait().unwrap();
    let payload = json!({ "cwd": t.base, "session_id": "c-r5", "hook_event_name": "PreToolUse", "tool_name": "TodoWrite", "tool_input": {} });
    let out = test_hook::pre_tool_use(&payload.to_string(), &honest).expect("refused");
    assert!(out.contains("stopped from outside"), "{out}");
}

#[test]
fn a_launch_is_the_one_whose_key_is_shown_not_the_one_named() {
    let t = Tree::new();
    t.w("b/x.md", "b's");
    let b = CompartmentId::new("company-b").unwrap();
    let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let (key, other) = (life::new_key().unwrap(), life::new_key().unwrap());
    assert!(key.len() == 64 && key != other);
    let mut more = serde_json::Map::new();
    more.insert("key_sha256".into(), json!(life::key_sha256(&key)));
    more.insert("role".into(), json!("reader"));
    life::start_with(&t.root, &b, "r7", "claude", child.id(), more).unwrap();
    // The log keeps the key's hash, never the key: reading the log does not make one the launch.
    let log = fs::read_to_string(audit::log_path(&t.root)).unwrap();
    assert!(log.contains(&life::key_sha256(&key)) && !log.contains(&key));

    // The hook: the launch's name alone, or with another launch's key, is refused.
    let root: &Path = &t.root;
    let read = |key: Option<&str>| {
        let env = hook::HookEnv { session: Some("company-b"), run: Some("r7"), root: Some(root), key, ..Default::default() };
        t.call_as(&env, "r7", "Read", json!({ "file_path": t.p("b/x.md") }))
    };
    assert!(read(None).expect("no key").contains("does not show its key"));
    assert!(read(Some(&other)).expect("another's key").contains("its key is another's"));
    assert_eq!(read(Some(&key)), None, "the launch itself reads its compartment");

    // Every other cpt command a session runs is held the same way, and to what was recorded.
    let l = life::launch(&t.root, "r7").unwrap().unwrap();
    assert!(l.claimed(Some(&key), Some("company-b"), Some("reader")).is_ok());
    assert!(l.claimed(Some(&key), Some("company-b"), None).is_ok(), "a bridge names no role");
    assert!(l.claimed(None, Some("company-b"), Some("reader")).unwrap_err().contains("does not show its key"));
    assert!(l.claimed(Some(&key), Some("company-c"), Some("reader")).unwrap_err().contains("was started for 'company-b'"));
    assert!(l.claimed(Some(&key), Some("company-b"), Some("coder")).unwrap_err().contains("was started as 'reader'"));
    let cpt = |key: Option<&str>| {
        let mut c = tree::cpt();
        c.args(["check", "read", "x.md"]).current_dir(t.p("b")).env("CPT_SESSION", "company-b").env("CPT_RUN", "r7").env("CPT_ROOT", &t.root);
        c.env("CPT_STATE_DIR", t.base.join("state")).env("CPT_CONFIG_DIR", t.base.join("config")).env_remove(life::KEY_ENV);
        if let Some(k) = key {
            c.env(life::KEY_ENV, k);
        }
        let o = c.output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    assert_eq!(cpt(Some(&key)).0, Some(0), "{}", cpt(Some(&key)).1);
    let (code, said) = cpt(None);
    assert!(code == Some(1) && said.contains("does not show its key"), "{code:?} {said}");
    let (code, said) = cpt(Some(&other));
    assert!(code == Some(1) && said.contains("its key is another's"), "{code:?} {said}");

    // A launch recorded before cpt gave keys has none to show.
    life::start_with(&t.root, &b, "r6", "claude", child.id(), serde_json::Map::new()).unwrap();
    assert!(life::launch(&t.root, "r6").unwrap().unwrap().claimed(None, Some("company-b"), None).is_ok());

    // Once the launch has ended, its key opens nothing.
    life::end(&t.root, "r7", "done").unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(life::launch(&t.root, "r7").unwrap().unwrap().claimed(Some(&key), Some("company-b"), Some("reader")).unwrap_err().contains("has ended"));
    let (code, said) = cpt(Some(&key));
    assert!(code == Some(1) && said.contains("has ended"), "{code:?} {said}");
}

#[test]
fn a_role_that_limits_writing_does_not_write_memory() {
    let t = Tree::new();
    let home = t.base.join("agents/company-b");
    fs::create_dir_all(&home).unwrap();
    let env = hook::HookEnv { session: Some("company-b"), run: Some("r6"), role: Some("reader"), agent_home: Some(&home), ..Default::default() };
    let no = t.call_as(&env, "r6", "Write", json!({ "file_path": home.join("memory.md"), "content": "x" })).expect("reader");
    assert!(no.contains("does not write the agent's memory"), "{no}");
    assert_eq!(t.call_as(&env, "r6", "Read", json!({ "file_path": home.join("memory.md") })), None);
}

#[test]
fn the_transcripts_the_cost_is_counted_from_are_not_written_by_the_session() {
    let t = Tree::new();
    let home = t.base.join("agents/company-b");
    // The list comes from the launch's record.
    let more = json!({ "protected": [home.join("projects/*/*.jsonl")] });
    let Value::Object(more) = more else { unreachable!() };
    life::start_with(&t.root, &CompartmentId::new("company-b").unwrap(), "r7", "claude", 1, more).unwrap();
    let env = hook::HookEnv { session: Some("company-b"), run: Some("r7"), agent_home: Some(&home), ..Default::default() };
    fs::create_dir_all(home.join("projects/x/memory")).unwrap();
    let no = t.call_as(&env, "r7", "Edit", json!({ "file_path": home.join("projects/x/t.jsonl") })).expect("transcript");
    assert!(no.contains("agent's settings"), "{no}");
    assert_eq!(t.call_as(&env, "r7", "Write", json!({ "file_path": home.join("projects/x/memory/m.md"), "content": "x" })), None);
}

// Second review.

#[test]
fn an_artifact_that_became_a_link_is_not_taken() {
    let t = Tree::new();
    let b = label::CompartmentId::new("company-b").unwrap();
    let p = work::place(Some(&b), &t.p("b")).unwrap();
    let id = work::open(&p, "report", vec![work::Criterion::Artifact(t.p("b/work/report.md"))], "agent").unwrap();
    fs::create_dir_all(t.p("b/work")).unwrap();
    std::os::unix::fs::symlink(t.p("a/secret.md"), t.p("b/work/report.md")).unwrap();
    let ev = work::evidence(&p, &id, 0, "", "agent").unwrap();
    assert!(!ev.ok && ev.detail.contains("not a plain file"), "{}", ev.detail);
    assert!(work::deliver(&p, &id, "", "agent").is_err());
    assert!(life::promote(&t.root, &t.p("b"), &b, &t.p("b/work/report.md"), "person", None).is_err());
    assert!(!t.p("b/out/report.md").exists());
}

#[test]
fn an_accept_copies_only_the_bytes_its_evidence_names() {
    let t = Tree::new();
    let b = label::CompartmentId::new("company-b").unwrap();
    fs::create_dir_all(t.p("b/work")).unwrap();
    fs::write(t.p("b/work/report.md"), "reviewed").unwrap();
    let reviewed = audit::sha256_hex(b"reviewed");
    // Rewritten after the check of its evidence: those bytes are not copied.
    fs::write(t.p("b/work/report.md"), "rewritten after the review").unwrap();
    let e = life::promote(&t.root, &t.p("b"), &b, &t.p("b/work/report.md"), "person", Some(&reviewed)).unwrap_err();
    assert!(e.contains("changed since its evidence"), "{e}");
    assert!(!t.p("b/out/report.md").exists());
    fs::write(t.p("b/work/report.md"), "reviewed").unwrap();
    let out = life::promote(&t.root, &t.p("b"), &b, &t.p("b/work/report.md"), "person", Some(&reviewed)).unwrap();
    assert_eq!(fs::read_to_string(out).unwrap(), "reviewed");
}

#[test]
fn a_path_from_home_is_refused_not_guessed() {
    let t = Tree::new();
    let why = t.call("r1", "Write", json!({ "file_path": "~/.zshrc", "content": "x" })).expect("refused");
    assert!(why.contains("starts with ~"), "{why}");
    assert!(t.call("r1", "Read", json!({ "file_path": "~/.codex/auth.json" })).is_some());
}

#[test]
fn common_passes_on_no_compartment_information() {
    let t = Tree::new();
    t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ac\"\nowner = \"company-a\"\nreader = \"common\"\npath = \"to-b\"\n");
    assert!(agreement::load(&t.root).unwrap_err().contains("common cannot be a reader"));
    t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
    // A tagged file put in common by hand is not read through common.
    t.w("common/.label.toml", "compartment = \"common\"\n");
    t.w("common/notes.md", "A's prices, copied");
    let o: origin::Origin = [origin::Source { agreement: "nda-ab".into(), owner: label::CompartmentId::new("company-a").unwrap() }].into();
    audit::append(&t.root, &json!({ "tool": "test", "access": "write", "allowed": true, "path": t.p("common/notes.md"), "derived_from": o })).unwrap();
    let c = label::CompartmentId::new("company-c").unwrap();
    let (_, d) = judge(Some(&c), Access::Read, &t.p("common/notes.md"), &t.root).unwrap();
    assert!(!d.allowed && d.reason.contains("not shared through common"), "{}", d.reason);
    // The shell of B takes it in: the shell can read common.
    assert_eq!(t.call("r9", "Bash", json!({ "command": "cat ../common/notes.md" })), None);
    assert_eq!(origin::of_session(&t.root, "r9").unwrap().len(), 1);
}

#[test]
fn a_label_at_the_root_is_no_compartment() {
    let t = Tree::new();
    t.w(".label.toml", "compartment = \"company-x\"\n");
    let e = locate(&t.p(".cpt/audit.jsonl"), &t.root).unwrap_err();
    assert!(e.message.contains("at the root of the managed tree"), "{e}");
}

#[test]
fn cpts_own_reader_stays_in_the_tree() {
    let t = Tree::new();
    let outside = t.base.join("elsewhere/company-a-memory.md");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, "A's memory").unwrap();
    let b = label::CompartmentId::new("company-b").unwrap();
    let who = hook::Who { agent_session: None, run: Some("r1"), session: Some(&b) };
    let env = perceive::Env { config_dir: None, state_dir: &t.base.join("state") };
    let e = perceive::perceive("read".parse().unwrap(), &outside, None, &t.p("b"), &who, &env).unwrap_err();
    assert!(e.contains("outside the managed tree"), "{e}");
}

#[path = "support/hook.rs"]
mod test_hook;
