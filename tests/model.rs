use cpt::*;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

/// root/                .cpt-root.toml
///   a/                 company-a (contract a-bedrock), secret.md
///   b/                 company-b (contract b-api, zero_retention OCR), secret.md
///   common/            common (any contract, any OCR/STT), howto.md
///   README.md          unlabeled
struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Tree {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        let w = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        w(ROOT_FILE, "");
        w("README.md", "index of everything");
        w("a/.label.toml", "compartment = \"company-a\"\nallow = [\"a-bedrock\", \"apple-ocr\"]\n");
        w("a/secret.md", "A only");
        w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"b-api\", \"cloud-ocr\", \"web\"]\n");
        w("b/secret.md", "B only");
        w("common/.label.toml", "compartment = \"common\"\nallow = [\"a-bedrock\", \"b-api\", \"cloud-ocr\", \"web\"]\n");
        w("common/howto.md", "my way of working");
        Tree { _tmp: tmp, root }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn check(&self, session: Option<&str>, access: Access, rel: &str) -> Decision {
        let s = session.map(|s| CompartmentId::new(s).unwrap());
        let r = locate(&self.p(rel), &self.root).expect("locate");
        decide(s.as_ref(), access, &r, &Context::NONE)
    }
    /// As the hook decides: a path cpt cannot place is refused.
    fn allowed(&self, session: Option<&str>, access: Access, rel: &str) -> bool {
        locate(&self.p(rel), &self.root).is_ok() && self.check(session, access, rel).allowed
    }
}

use Access::{Read, Write};

#[test]
fn own_compartment_is_readable_and_writable() {
    let t = Tree::new();
    assert!(t.allowed(Some("company-a"), Read, "a/secret.md"));
    assert!(t.allowed(Some("company-a"), Write, "a/secret.md"));
    assert!(t.allowed(Some("company-a"), Write, "a/new/dir/note.md"), "new files inside own compartment");
}

#[test]
fn other_compartment_is_neither_readable_nor_writable() {
    let t = Tree::new();
    let d = t.check(Some("company-a"), Read, "b/secret.md");
    assert!(!d.allowed);
    assert!(d.reason.contains("another compartment") && !d.reason.contains("company-b"), "the other compartment is not named: {}", d.reason);
    assert!(!t.allowed(Some("company-a"), Write, "b/secret.md"));
    assert!(!t.allowed(Some("company-a"), Read, "b"), "the folder itself (Glob/Grep target)");
}

#[test]
fn common_is_read_only_from_other_compartments() {
    let t = Tree::new();
    assert!(t.allowed(Some("company-a"), Read, "common/howto.md"));
    assert!(!t.allowed(Some("company-a"), Write, "common/howto.md"));
    assert!(!t.allowed(Some("company-a"), Write, "common/from-a.md"));
    assert!(t.allowed(Some("common"), Write, "common/howto.md"));
}

#[test]
fn unlabeled_paths_in_a_managed_tree_are_closed() {
    let t = Tree::new();
    assert!(!t.allowed(Some("company-a"), Read, "README.md"));
    assert!(!t.allowed(Some("company-a"), Read, "."), "grepping the whole tree would cross every compartment");
    assert!(!t.allowed(Some("company-a"), Write, "stray.md"));
}

#[test]
fn unmanaged_paths_are_readable_but_not_writable() {
    let t = Tree::new();
    let outside = t.root.parent().unwrap().join("elsewhere.txt");
    fs::write(&outside, "x").unwrap();
    let r = locate(&outside, &t.root).unwrap();
    assert_eq!(r.location, Location::Unmanaged);
    let a = CompartmentId::new("company-a").unwrap();
    assert!(decide(Some(&a), Read, &r, &Context::NONE).allowed);
    assert!(!decide(Some(&a), Write, &r, &Context::NONE).allowed);
}

#[test]
fn a_session_with_no_compartment_sees_only_common() {
    let t = Tree::new();
    assert!(!t.allowed(None, Read, "a/secret.md"));
    assert!(t.allowed(None, Read, "common/howto.md"));
    assert!(!t.allowed(None, Write, "common/howto.md"));
}

#[test]
fn markers_cannot_be_written_from_a_session() {
    let t = Tree::new();
    assert!(!t.allowed(Some("company-a"), Write, "a/.label.toml"), "relabel own folder");
    assert!(!t.allowed(Some("company-a"), Write, "a/sub/.label.toml"), "plant a label claiming another compartment");
    assert!(!t.allowed(Some("company-a"), Write, "a/.cpt-root.toml"));
}

#[test]
fn nearest_label_wins_for_nested_compartments() {
    let t = Tree::new();
    fs::create_dir_all(t.p("a/shared-with-b")).unwrap();
    fs::write(t.p("a/shared-with-b/.label.toml"), "compartment = \"company-b2\"\n").unwrap();
    // Not named by the outer label: nobody's.
    assert!(!t.allowed(Some("company-a"), Read, "a/shared-with-b/x.md"));
    assert!(!t.allowed(Some("company-b2"), Write, "a/shared-with-b/x.md"));
    let outer = fs::read_to_string(t.p("a/.label.toml")).unwrap();
    fs::write(t.p("a/.label.toml"), format!("inner = [\"shared-with-b\"]\n{outer}")).unwrap();
    assert!(!t.allowed(Some("company-a"), Read, "a/shared-with-b/x.md"));
    assert!(t.allowed(Some("company-b2"), Write, "a/shared-with-b/x.md"));
}

#[test]
fn a_label_a_session_plants_gives_nothing_away() {
    let t = Tree::new();
    // Written by company-a's shell: claims company-b, which has its own folder.
    fs::create_dir_all(t.p("a/work/x")).unwrap();
    fs::write(t.p("a/work/x/.label.toml"), "compartment = \"company-b\"\nallow = [\"web\"]\n").unwrap();
    fs::write(t.p("a/work/x/secret.txt"), "a's").unwrap();
    assert!(!t.allowed(Some("company-b"), Read, "a/work/x/secret.txt"));
    assert!(!t.allowed(Some("company-b"), Write, "a/work/x/new.txt"));
    assert!(cpt::run::compartments(&t.root).unwrap().iter().all(|(_, d)| !d.ends_with("work/x")));
    // Any letter case of a marker is refused to the file tools.
    assert!(!t.allowed(Some("company-a"), Write, "a/work/y/.LABEL.toml"));
    assert!(!t.allowed(Some("company-a"), Write, "a/work/y/.Cpt-Root.toml"));
    // A root file inside the tree starts no new tree.
    fs::write(t.p("a/work/.cpt-root.toml"), "").unwrap();
    fs::write(t.p("a/work/mine.txt"), "").unwrap();
    assert!(t.allowed(Some("company-a"), Read, "a/work/mine.txt"));
    assert_eq!(cpt::locate::find_root(&t.p("a/work")).unwrap(), t.root);
}

#[cfg(unix)]
#[test]
fn symlinks_are_judged_by_where_they_point() {
    let t = Tree::new();
    std::os::unix::fs::symlink(t.p("b/secret.md"), t.p("a/looks-like-a.md")).unwrap();
    assert!(!t.allowed(Some("company-a"), Read, "a/looks-like-a.md"));

    std::os::unix::fs::symlink(t.p("b"), t.p("a/b-dir")).unwrap();
    assert!(!t.allowed(Some("company-a"), Write, "a/b-dir/new.md"), "new file through a linked folder");

    std::os::unix::fs::symlink(t.p("b/not-yet.md"), t.p("a/dangling.md")).unwrap();
    let err = locate(&t.p("a/dangling.md"), &t.root).unwrap_err();
    assert!(err.message.contains("dangling"), "{err}");
}

#[test]
fn parent_dir_tricks_resolve_to_the_real_place() {
    let t = Tree::new();
    assert!(!t.allowed(Some("company-a"), Read, "a/../b/secret.md"));
    let err = locate(&t.p("a/missing/../../b/x.md"), &t.root).unwrap_err();
    assert!(err.message.contains(".."), "{err}");
}

#[test]
fn bad_labels_are_errors_not_open_doors() {
    let t = Tree::new();
    fs::write(t.p("b/.label.toml"), "compartment = \"Company B\"\n").unwrap();
    assert!(locate(&t.p("b/secret.md"), &t.root).is_err());
    fs::write(t.p("b/.label.toml"), "compartment = \"company-b\"\ntypo = 1\n").unwrap();
    assert!(locate(&t.p("b/secret.md"), &t.root).is_err());
}

#[test]
fn nothing_is_allowed_by_default() {
    let label = Label::parse("compartment = \"self\"\n").unwrap();
    assert!(label.allow.is_empty());
    assert!(Label::parse("compartment = \"self\"\nallow = [\"\"]\n").is_err());
    let old = Label::parse("compartment = \"self\"\n[processing]\nllm = \"x\"\n").unwrap_err();
    assert!(old.contains("processing"), "the old format is refused, not ignored: {old}");
}

fn merged(t: &Tree, rels: &[&str]) -> Merged {
    let inputs: Vec<_> = rels.iter().map(|r| locate(&t.p(r), &t.root).unwrap()).collect();
    merge(&inputs).unwrap()
}

#[test]
fn policy_keeps_what_every_input_allows() {
    let t = Tree::new();
    let set = |v: &[&str]| Some(v.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>());
    let one = merged(&t, &["b/secret.md", "common/howto.md"]);
    assert_eq!(one.allow, set(&["b-api", "cloud-ocr", "web"]));
    assert!(one.allows("cloud-ocr") && !one.allows("a-bedrock"));

    let two = merged(&t, &["a/secret.md", "b/secret.md"]);
    assert_eq!(two.allow, set(&[]), "the two compartments share no connection");
    assert_eq!(two.compartments.len(), 2);

    let none: Vec<cpt::Resolved> = Vec::new();
    assert!(merge(&none).unwrap().allows("anything"), "no labeled input, no constraint");
}

#[test]
fn policy_refuses_unlabeled_inputs() {
    let t = Tree::new();
    let inputs = vec![locate(&t.p("README.md"), &t.root).unwrap()];
    assert!(merge(&inputs).is_err());
}

// ---- Claude Code hook ----

fn hook(t: &Tree, cwd: &Path, session: Option<&str>, tool: &str, input: serde_json::Value) -> Option<String> {
    let _ = t;
    let payload = json!({
        "session_id": "s", "hook_event_name": "PreToolUse", "cwd": cwd,
        "tool_name": tool, "tool_input": input,
    });
    test_hook::pre_tool_use_unpinned(&payload.to_string(), session)
}

fn is_deny(out: &Option<String>) -> bool {
    out.as_deref().is_some_and(|s| {
        let v: serde_json::Value = serde_json::from_str(s).unwrap();
        v["hookSpecificOutput"]["permissionDecision"] == "deny"
    })
}

#[test]
fn hook_takes_the_session_from_the_working_directory() {
    let t = Tree::new();
    let cwd = t.p("a");
    assert_eq!(hook(&t, &cwd, None, "Read", json!({"file_path": "secret.md"})), None, "silent = allow");
    assert!(is_deny(&hook(&t, &cwd, None, "Read", json!({"file_path": t.p("b/secret.md")}))));
    assert!(is_deny(&hook(&t, &cwd, None, "Edit", json!({"file_path": "../common/howto.md"}))));
    assert!(is_deny(&hook(&t, &cwd, None, "Write", json!({"file_path": ".label.toml"}))));
}

#[test]
fn hook_env_session_overrides_the_directory() {
    let t = Tree::new();
    let out = hook(&t, &t.p("a"), Some("company-b"), "Read", json!({"file_path": "secret.md"}));
    assert!(is_deny(&out));
}

#[test]
fn hook_checks_search_tools_and_glob_escapes() {
    let t = Tree::new();
    let cwd = t.p("a");
    assert_eq!(hook(&t, &cwd, None, "Grep", json!({"pattern": "x"})), None);
    assert!(is_deny(&hook(&t, &cwd, None, "Grep", json!({"pattern": "x", "path": t.root}))));
    assert_eq!(hook(&t, &cwd, None, "Glob", json!({"pattern": "**/*.md"})), None);
    assert!(is_deny(&hook(&t, &cwd, None, "Glob", json!({"pattern": "../b/**/*.md"}))));
    let abs = format!("{}/**", t.p("b").display());
    assert!(is_deny(&hook(&t, &cwd, None, "Glob", json!({"pattern": abs}))));
}

#[test]
fn hook_fails_closed_and_ignores_other_tools() {
    let t = Tree::new();
    let cwd = t.p("a");
    assert_eq!(hook(&t, &cwd, None, "Bash", json!({"command": "ls"})), None, "shell is out of scope");
    assert!(is_deny(&test_hook::pre_tool_use_unpinned("not json", None)));
    assert!(is_deny(&hook(&t, &cwd, None, "Read", json!({}))));
    assert!(is_deny(&hook(&t, &cwd, Some("Bad Name"), "Read", json!({"file_path": "secret.md"}))));
}

// ---- installed for every Claude Code session ----

#[test]
fn a_session_outside_every_compartment_writes_ordinary_projects() {
    let t = Tree::new();
    let elsewhere = t.root.parent().unwrap().join("other-project/main.rs");
    let r = locate(&elsewhere, &t.root).unwrap();
    assert!(decide(None, Write, &r, &Context::NONE).allowed, "ordinary projects keep working");
    let a = CompartmentId::new("company-a").unwrap();
    assert!(!decide(Some(&a), Write, &r, &Context::NONE).allowed, "a compartment session still may not write outside");
}

fn pinned(t: &Tree, state: &Path, id: &str, event: &str, cwd: &Path, tool_input: Option<serde_json::Value>) -> Option<String> {
    let _ = t;
    let mut payload = json!({ "session_id": id, "hook_event_name": event, "cwd": cwd });
    if let Some(ti) = tool_input {
        payload["tool_name"] = json!("Read");
        payload["tool_input"] = ti;
    }
    test_hook::pre_tool_use(&payload.to_string(), &hook::HookEnv { session: None, state_dir: Some(state), run: None, ..Default::default() })
}

#[test]
fn the_compartment_is_pinned_when_the_session_starts() {
    let t = Tree::new();
    let state = tempfile::tempdir().unwrap();
    assert_eq!(pinned(&t, state.path(), "s1", "SessionStart", &t.p("a"), None), None);
    // Later the session has moved to b's folder: it is still company-a.
    let out = pinned(&t, state.path(), "s1", "PreToolUse", &t.p("b"), Some(json!({"file_path": "secret.md"})));
    assert!(is_deny(&out), "cd into another compartment must not switch compartments");
    let out = pinned(&t, state.path(), "s1", "PreToolUse", &t.p("b"), Some(json!({"file_path": t.p("a/secret.md")})));
    assert_eq!(out, None);
}

#[test]
fn a_session_started_outside_stays_outside() {
    let t = Tree::new();
    let state = tempfile::tempdir().unwrap();
    let home = t.root.parent().unwrap().to_path_buf();
    assert_eq!(pinned(&t, state.path(), "s2", "SessionStart", &home, None), None);
    let out = pinned(&t, state.path(), "s2", "PreToolUse", &t.p("a"), Some(json!({"file_path": "secret.md"})));
    assert!(is_deny(&out));
}

#[test]
fn without_session_start_the_first_call_pins() {
    let t = Tree::new();
    let state = tempfile::tempdir().unwrap();
    assert_eq!(pinned(&t, state.path(), "s3", "PreToolUse", &t.p("a"), Some(json!({"file_path": "secret.md"}))), None);
    let out = pinned(&t, state.path(), "s3", "PreToolUse", &t.p("b"), Some(json!({"file_path": "secret.md"})));
    assert!(is_deny(&out));
}

#[test]
fn odd_session_ids_are_refused() {
    let t = Tree::new();
    let state = tempfile::tempdir().unwrap();
    let out = pinned(&t, state.path(), "../../etc", "PreToolUse", &t.p("a"), Some(json!({"file_path": "secret.md"})));
    assert!(is_deny(&out));
}

#[test]
fn codex_tools_are_judged_by_what_they_reach() {
    let t = tree_for_codex();
    let codex = cpt::adapter::for_agent(cpt::connect::Agent::Builtin("codex")).unwrap();
    let env = hook::HookEnv { session: Some("company-b"), ..Default::default() };
    let hook = |tool: &str, input: serde_json::Value| {
        let payload = serde_json::json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": t.join("b"),
                                          "tool_name": tool, "tool_input": input });
        hook::check(codex, &payload.to_string(), &env, &t.join("b")).map(|r| cpt::adapter::claude_deny(&r))
    };
    // Each agent's tools are its adapter's: Claude Code does not know apply_patch.
    let claude = cpt::adapter::for_agent(cpt::connect::Agent::Builtin("claude")).unwrap();
    let payload = serde_json::json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": t.join("b"),
                                      "tool_name": "apply_patch", "tool_input": { "command": "*** Add File: work/x.md" } });
    assert!(hook::check(claude, &payload.to_string(), &env, &t.join("b")).unwrap().contains("does not know"));
    assert_eq!(hook("Bash", serde_json::json!({ "command": "ls" })), None, "Codex reports its shell as Bash");
    let patch = |file: &str| format!("*** Begin Patch\n*** Add File: {file}\n+hello\n*** End Patch\n");
    assert_eq!(hook("apply_patch", serde_json::json!({ "command": patch("work/x.md") })), None, "own folder");
    assert!(hook("apply_patch", serde_json::json!({ "command": patch("../a/x.md") })).unwrap().contains("deny"), "another compartment");
    assert!(hook("apply_patch", serde_json::json!({ "command": patch("inbox/x.md") })).unwrap().contains("deny"), "a fixed area");
    let moved = "*** Begin Patch\n*** Update File: work/x.md\n*** Move to: ../a/y.md\n@@\n-a\n+b\n*** End Patch\n";
    assert!(hook("apply_patch", serde_json::json!({ "command": moved })).unwrap().contains("deny"), "a move out");
    assert!(hook("view_image", serde_json::json!({ "path": t.join("a/p.png") })).unwrap().contains("deny"));
    assert_eq!(hook("update_plan", serde_json::json!({})), None);
    assert_eq!(hook("spawn_agent", serde_json::json!({})), None);
    assert!(hook("some_new_codex_tool", serde_json::json!({})).unwrap().contains("does not know"));
    assert_eq!(
        hook::patch_files("*** Begin Patch\n*** Delete File: a.md\n*** Update File: b.md\n*** Move to: c.md\n*** End Patch"),
        [std::path::PathBuf::from("a.md"), "b.md".into(), "c.md".into()]
    );
}

fn tree_for_codex() -> std::path::PathBuf {
    let tmp = tempfile::tempdir().unwrap().keep();
    let root = tmp.canonicalize().unwrap();
    let w = |rel: &str, text: &str| {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    w(ROOT_FILE, "");
    w("a/.label.toml", "compartment = \"company-a\"\n");
    w("a/p.png", "png");
    w("b/.label.toml", "compartment = \"company-b\"\n");
    w("b/work/.keep", "");
    w("b/inbox/.keep", "");
    root
}

#[test]
fn devin_tools_are_judged_by_what_they_reach() {
    let t = tree_for_codex();
    let env = hook::HookEnv { session: Some("company-b"), ..Default::default() };
    // Devin may send no cwd: the hook's own directory stands in.
    let hook = |tool: &str, input: serde_json::Value| {
        let payload = serde_json::json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "tool_name": tool, "tool_input": input });
        test_hook::devin(&payload.to_string(), &env, &t.join("b"))
    };
    let denied = |out: Option<String>| out.as_deref().and_then(cpt::adapter::claude_denied_reason);
    assert_eq!(hook("read", serde_json::json!({ "file_path": t.join("b/work/.keep") })), None);
    assert!(denied(hook("read", serde_json::json!({ "file_path": t.join("a/p.png") }))).is_some());
    assert!(denied(hook("edit", serde_json::json!({ "path": "inbox/x.md" }))).is_some(), "a fixed area, relative path");
    assert_eq!(hook("write", serde_json::json!({ "file_path": "work/x.md" })), None);
    assert!(denied(hook("write", serde_json::json!({}))).is_some(), "no path, no write");
    assert!(denied(hook("glob", serde_json::json!({ "pattern": "../a/**" }))).is_some());
    assert_eq!(hook("exec", serde_json::json!({ "command": "ls" })), None, "the sandbox confines commands");
    assert!(denied(hook("webfetch", serde_json::json!({ "url": "https://example.com" }))).unwrap().contains("'web'"));
    assert!(denied(hook("request_scope", serde_json::json!({ "scope": "Write(/**)" }))).is_some());
    assert!(denied(hook("run_subagent", serde_json::json!({}))).is_some());
    assert_eq!(hook("mcp_call_tool", serde_json::json!({ "server": "cpt", "tool": "read" })), None);
    assert!(denied(hook("mcp_call_tool", serde_json::json!({ "server": "gmail" }))).is_some());
}

#[path = "support/hook.rs"]
mod test_hook;
