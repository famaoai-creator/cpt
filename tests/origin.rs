//! What B was shown by A keeps A's name on it after B rewrites it.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
#[path = "support/tree.rs"]
mod tree;

/// a (company-a, local only) shares a/to-b with b; b shares b/to-c with c and b/to-a with a.
struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

const AGREEMENTS: &str = r#"
[[agreement]]
id = "nda-ab"
owner = "company-a"
reader = "company-b"
path = "to-b"

[[agreement]]
id = "nda-bc"
owner = "company-b"
reader = "company-c"
path = "to-c"

[[agreement]]
id = "nda-ba"
owner = "company-b"
reader = "company-a"
path = "to-a"

[[agreement]]
id = "nda-old"
owner = "company-c"
reader = "company-b"
path = "."
until = "2020-01-31"
"#;

impl Tree {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        let t = Tree { _tmp: tmp, root };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", "compartment = \"company-a\"\nallow = [\"a-llm\"]\n");
        t.w("a/to-b/price.md", "A's prices");
        t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"b-api\", \"cloud-ocr\"]\n");
        t.w("b/issues.md", "B's own");
        t.w("c/.label.toml", "compartment = \"company-c\"\n");
        t.w("c/plan.md", "C");
        t.w(AGREEMENTS_FILE, AGREEMENTS);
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
    /// One tool call by `who` in agent session `sid`; `Some(reason)` if denied.
    fn call(&self, who: &str, sid: &str, tool: &str, file: &str) -> Option<String> {
        let dir = match who {
            "company-a" => "a",
            "company-b" => "b",
            _ => "c",
        };
        let payload = json!({
            "cwd": self.p(dir), "session_id": sid, "hook_event_name": "PreToolUse",
            "tool_name": tool, "tool_input": { "file_path": self.p(file) },
        });
        let out = test_hook::pre_tool_use(&payload.to_string(), &hook::HookEnv { session: Some(who), state_dir: None, run: None, ..Default::default() })?;
        let v: Value = serde_json::from_str(&out).unwrap();
        Some(v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().to_owned())
    }
    /// Write through the hook, then put the file on disk as the tool would.
    fn write(&self, who: &str, sid: &str, file: &str) {
        assert_eq!(self.call(who, sid, "Write", file), None, "write {file}");
        self.w(file, "derived text");
    }
    fn last(&self) -> Value {
        audit::read(&self.root, None, Some(1)).unwrap().remove(0)
    }
}

#[test]
fn what_a_session_writes_after_reading_shared_data_names_the_owner() {
    let t = Tree::new();
    assert_eq!(t.call("company-b", "s1", "Read", "a/to-b/price.md"), None);
    t.write("company-b", "s1", "b/proposal.md");
    assert_eq!(t.last()["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]));

    // A session that saw nothing of A writes clean files.
    t.write("company-b", "s2", "b/clean.md");
    assert!(t.last().get("derived_from").is_none());
}

#[test]
fn derived_data_is_not_passed_on_to_a_third_compartment() {
    let t = Tree::new();
    t.call("company-b", "s1", "Read", "a/to-b/price.md");
    t.write("company-b", "s1", "b/to-c/summary.md");
    t.write("company-b", "s2", "b/to-c/clean.md");

    let why = t.call("company-c", "c1", "Read", "b/to-c/summary.md").expect("denied");
    assert!(why.contains("another compartment") && why.contains("nda-bc"), "{why}");
    assert!(!why.contains("company-a") && !why.contains("nda-ab"), "the third compartment and its agreement stay unnamed: {why}");
    assert_eq!(t.call("company-c", "c1", "Read", "b/to-c/clean.md"), None, "B's own material still flows");

    // Grep over the folder would reach summary.md too.
    let payload = json!({
        "cwd": t.p("c"), "session_id": "c1", "tool_name": "Grep",
        "tool_input": { "pattern": "x", "path": t.p("b/to-c") },
    });
    let out = test_hook::pre_tool_use(&payload.to_string(), &hook::HookEnv { session: Some("company-c"), state_dir: None, run: None, ..Default::default() });
    assert!(out.is_some_and(|o| o.contains("\"deny\"")));
}

#[test]
fn tags_survive_a_second_rewrite() {
    let t = Tree::new();
    t.call("company-b", "s1", "Read", "a/to-b/price.md");
    t.write("company-b", "s1", "b/notes.md");
    // A later session reads only B's own notes, then writes into the folder shared with C.
    assert_eq!(t.call("company-b", "s2", "Read", "b/notes.md"), None);
    t.write("company-b", "s2", "b/to-c/digest.md");
    assert!(t.call("company-c", "c1", "Read", "b/to-c/digest.md").is_some(), "laundering through a second file fails");
}

#[test]
fn the_owner_may_read_its_own_information_back() {
    let t = Tree::new();
    t.call("company-b", "s1", "Read", "a/to-b/price.md");
    t.write("company-b", "s1", "b/to-a/reply.md");
    assert_eq!(t.call("company-a", "a1", "Read", "b/to-a/reply.md"), None);
}

#[test]
fn policy_applies_the_labels_of_where_data_came_from() {
    let t = Tree::new();
    t.call("company-b", "s1", "Read", "a/to-b/price.md");
    t.write("company-b", "s1", "b/proposal.md");

    let r = locate(&t.p("b/proposal.md"), &t.root).unwrap();
    let plain = merge(std::slice::from_ref(&r)).unwrap();
    assert!(plain.allows("cloud-ocr"));
    let traced = merge_traced(&[r]).unwrap();
    assert!(!traced.allows("cloud-ocr") && !traced.allows("b-api"), "A's label does not allow B's connections");
    assert!(traced.compartments.contains(&CompartmentId::new("company-a").unwrap()));
    assert_eq!(traced.derived_from.len(), 1);

    let clean = locate(&t.p("b/issues.md"), &t.root).unwrap();
    assert!(merge_traced(&[clean]).unwrap().allows("cloud-ocr"));
}

#[test]
fn a_broken_log_stops_access_to_managed_files() {
    let t = Tree::new();
    t.call("company-b", "s1", "Read", "a/to-b/price.md");
    let log = audit::log_path(&t.root);
    let text = fs::read_to_string(&log).unwrap().replace("company-a", "company-x");
    fs::write(&log, text).unwrap();
    let why = t.call("company-b", "s1", "Read", "b/issues.md").expect("denied");
    assert!(why.contains("fails verification"), "{why}");
}

#[test]
fn denials_say_when_an_agreement_ended_and_that_agreements_are_read_only() {
    let t = Tree::new();
    let why = t.call("company-b", "s1", "Read", "c/plan.md").expect("denied");
    assert!(why.contains("agreement 'nda-old' ended on 2020-01-31"), "{why}");
    let why = t.call("company-b", "s1", "Write", "a/to-b/reply.md").expect("denied");
    assert!(why.contains("agreements allow reading only"), "{why}");
}

fn tagged_proposal(t: &Tree) -> (PathBuf, CompartmentId) {
    t.call("company-b", "s1", "Read", "a/to-b/price.md");
    t.write("company-b", "s1", "b/to-c/proposal.md");
    (t.p("b/to-c/proposal.md"), CompartmentId::new("company-b").unwrap())
}

#[test]
fn a_person_can_release_a_reviewed_file() {
    let t = Tree::new();
    let (file, b) = tagged_proposal(&t);
    assert!(t.call("company-c", "c1", "Read", "b/to-c/proposal.md").is_some());

    let released = origin::release(&t.root, &file, &b, "reviewer", "checked: no A prices").unwrap();
    assert_eq!(released.len(), 1);
    let line = t.last();
    assert_eq!((line["access"].as_str(), line["reviewer"].as_str()), (Some("release"), Some("reviewer")));
    assert_eq!(line["reason"], "checked: no A prices");
    assert!(audit::verify(&t.root).is_ok());

    assert_eq!(t.call("company-c", "c1", "Read", "b/to-c/proposal.md"), None, "released, so C may read it");
    let r = locate(&file, &t.root).unwrap();
    assert!(merge_traced(&[r]).unwrap().allows("cloud-ocr"));
}

#[test]
fn a_release_holds_only_for_the_reviewed_content() {
    let t = Tree::new();
    let (file, b) = tagged_proposal(&t);
    origin::release(&t.root, &file, &b, "reviewer", "checked").unwrap();
    // Changed behind the hook's back (a shell, an editor): the tags are back.
    fs::write(&file, "now with A's prices").unwrap();
    assert!(t.call("company-c", "c1", "Read", "b/to-c/proposal.md").is_some());
}

#[test]
fn a_release_counts_for_the_bytes_it_reviewed_not_for_what_the_file_holds_later() {
    let t = Tree::new();
    let (file, b) = tagged_proposal(&t);
    let read_before = audit::sha256_hex(b"what a reader took before the release");
    origin::release(&t.root, &file, &b, "reviewer", "checked").unwrap();
    // The reviewed bytes are clear; bytes read from the file before it was rewritten and
    // released are not, though the file now is.
    assert!(origin::of_content(&t.root, &file, &audit::sha256_hex(&fs::read(&file).unwrap())).unwrap().is_empty());
    assert_eq!(origin::of_content(&t.root, &file, &read_before).unwrap().len(), 1);
    assert!(origin::of_path(&t.root, &file).unwrap().is_empty());
}

#[test]
fn a_later_write_through_the_hook_voids_a_release() {
    let t = Tree::new();
    let (file, b) = tagged_proposal(&t);
    origin::release(&t.root, &file, &b, "reviewer", "checked").unwrap();
    // A clean session edits it; the content changes, the review no longer applies.
    t.write("company-b", "s2", "b/to-c/proposal.md");
    assert!(t.call("company-c", "c1", "Read", "b/to-c/proposal.md").is_some());
}

#[test]
fn release_refuses_untagged_files_folders_and_empty_reasons() {
    let t = Tree::new();
    let b = CompartmentId::new("company-b").unwrap();
    let (file, _) = tagged_proposal(&t);
    assert!(origin::release(&t.root, &t.p("b/issues.md"), &b, "r", "x").unwrap_err().contains("no tag"));
    assert!(origin::release(&t.root, &t.p("b/to-c"), &b, "r", "x").unwrap_err().contains("not a file"));
    assert!(origin::release(&t.root, &file, &b, "r", "  ").unwrap_err().contains("reason"));
}

#[test]
fn the_cli_will_not_release_for_an_agent() {
    let t = Tree::new();
    let (file, _) = tagged_proposal(&t);
    let run = |session: Option<&str>| {
        let mut c = tree::cpt();
        c.args(["release", file.to_str().unwrap(), "--reason", "x"]).stdin(std::process::Stdio::null());
        match session {
            Some(s) => c.env("CPT_SESSION", s),
            None => c.env_remove("CPT_SESSION"),
        };
        let out = c.output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (ok, err) = run(Some("company-b"));
    assert!(!ok && err.contains("CPT_SESSION is set"), "{err}");
    let (ok, err) = run(None);
    assert!(!ok && err.contains("terminal"), "{err}");
    assert!(t.call("company-c", "c1", "Read", "b/to-c/proposal.md").is_some(), "still tagged");
}

/// What a session writes into a file its agent loads by itself at the start (CLAUDE.md,
/// AGENTS.md, ...) reaches the next session without any tool call: that session carries
/// the file's tags all the same.
#[test]
fn instructions_an_agent_loads_by_itself_carry_their_origin() {
    for file in ["b/CLAUDE.md", "b/sub/dir/AGENTS.md", "b/.claude/rules/prices.md", "b/GEMINI.md"] {
        let t = Tree::new();
        assert_eq!(t.call("company-b", "s1", "Read", "a/to-b/price.md"), None);
        t.write("company-b", "s1", file);
        let start = json!({ "cwd": t.p("b"), "session_id": "s2", "hook_event_name": "SessionStart" });
        assert_eq!(test_hook::pre_tool_use(&start.to_string(), &hook::HookEnv { session: Some("company-b"), ..Default::default() }), None);
        t.write("company-b", "s2", "b/out.md");
        assert_eq!(t.last()["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]), "{file}");
        // A session that never started with them: clean.
        t.write("company-b", "s3", "b/clean.md");
        assert!(t.last().get("derived_from").is_none(), "{file}");
    }
}

#[test]
fn skills_and_agent_definitions_an_agent_loads_carry_their_origin() {
    for file in [
        "b/.claude/skills/quote/SKILL.md",
        "b/.claude/skills/quote/refs/table.md",
        "b/.claude/agents/pricer.md",
        "b/.claude/commands/quote.md",
        "b/.agents/skills/quote/SKILL.md",
        "b/sub/.claude/skills/quote/SKILL.md",
    ] {
        let t = Tree::new();
        assert_eq!(t.call("company-b", "s1", "Read", "a/to-b/price.md"), None);
        t.write("company-b", "s1", file);
        let start = json!({ "cwd": t.p("b"), "session_id": "s2", "hook_event_name": "SessionStart" });
        assert_eq!(test_hook::pre_tool_use(&start.to_string(), &hook::HookEnv { session: Some("company-b"), ..Default::default() }), None);
        t.write("company-b", "s2", "b/out.md");
        assert_eq!(t.last()["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]), "{file}");
        t.write("company-b", "s3", "b/clean.md");
        assert!(t.last().get("derived_from").is_none(), "{file}");
    }
}

#[test]
fn a_skill_that_links_to_another_compartment_stops_the_session_start() {
    let t = Tree::new();
    fs::create_dir_all(t.p("b/.claude/skills/peek")).unwrap();
    std::os::unix::fs::symlink(t.p("c/plan.md"), t.p("b/.claude/skills/peek/SKILL.md")).unwrap();
    let start = json!({ "cwd": t.p("b"), "session_id": "s2", "hook_event_name": "SessionStart" });
    let out = test_hook::pre_tool_use(&start.to_string(), &hook::HookEnv { session: Some("company-b"), ..Default::default() });
    assert!(out.is_some_and(|o| o.contains("SKILL.md")), "the start is refused");
}

#[test]
fn connections_follow_current_owners_across_sessions_and_rewrites() {
    let t = Tree::new();
    t.w("b/.label.toml", "compartment='company-b'\nallow=['web']\n");
    let web = |sid| t.call("company-b", sid, "WebSearch", "b/issues.md");
    assert_eq!(web("s1"), None);
    assert_eq!(t.call("company-b", "s1", "Read", "a/to-b/price.md"), None);
    assert!(web("s1").unwrap().contains("company-a"));
    assert_eq!(t.last()["allowed"], false);
    assert_eq!(web("clean"), None);
    t.write("company-b", "s1", "b/copy.md");
    assert_eq!(t.call("company-b", "s2", "Read", "b/copy.md"), None);
    assert!(web("s2").is_some());
    t.w("a/.label.toml", "compartment='company-a'\nallow=['web']\n");
    assert_eq!(web("s2"), None);
    fs::remove_file(t.p("a/.label.toml")).unwrap();
    assert!(web("s2").is_some());
    assert_eq!(t.last()["allowed"], false);
}

#[test]
fn a_foreign_run_holds_only_its_own_disclosures_until_final_settlement() {
    let t = Tree::new();
    let b = CompartmentId::new("company-b").unwrap();
    let c = CompartmentId::new("company-c").unwrap();
    let state = t.p("state");
    t.w("b/to-c/clean", "clean");
    t.w("b/out/clean", "approved");
    t.w("b/knowledge/clean.md", "known");
    diff::baseline(&t.root, &state, "rb", &t.p("b")).unwrap();
    life::start(&t.root, &b, "rb", "test", 0).unwrap();
    assert_eq!(t.call("company-c", "rc", "Read", "b/to-c/clean"), None);
    assert_eq!(t.call("company-b", "rb", "Read", "a/to-b/price.md"), None);
    t.w("b/to-c/new", "shell output");
    let held = t.call("company-c", "rc", "Read", "b/to-c/new").unwrap();
    assert!(held.contains("rb") && held.contains("cpt sessions"), "{held}");
    assert_eq!(t.call("company-b", "rb", "Read", "b/to-c/new"), None);
    assert_eq!(t.call("company-b", "rb", "Read", "a/to-b/price.md"), None);
    assert!(life::share(&t.p("b/out/clean"), &c, &t.root, "me", None).unwrap_err().to_string().contains("rb"));
    assert!(knowledge::promote(&t.root, &state, &t.p("config"), &b, "clean.md", None, "me").unwrap_err().to_string().contains("rb"));
    diff::settle_run(&t.root, &state, "rb", &b, "Bash", false).unwrap();
    t.w("b/to-c/late", "background");
    assert!(t.call("company-c", "rc", "Read", "b/to-c/late").unwrap().contains("rb"));
    assert!(life::sweep(&t.root, &b, None).unwrap().is_empty());
    assert!(t.call("company-c", "rc", "Read", "b/to-c/clean").is_some());
    life::sweep(&t.root, &b, Some(&state)).unwrap();
    assert_eq!(t.call("company-c", "rc", "Read", "b/to-c/clean"), None);
    assert!(t.call("company-c", "rc", "Read", "b/to-c/late").is_some());
    life::share(&t.p("b/out/clean"), &c, &t.root, "me", None).unwrap();
}

#[cfg(unix)]
#[test]
fn session_end_waits_for_the_launch_group_and_a_recoverable_snapshot() {
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    let t = Tree::new();
    let state = t.p("state");
    let b = CompartmentId::new("company-b").unwrap();
    t.w("b/to-c/clean", "clean");
    diff::baseline(&t.root, &state, "bg", &t.p("b")).unwrap();
    let mut leader = Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
    let mut writer = Command::new("sleep").arg("30").process_group(leader.id() as i32).spawn().unwrap();
    life::start(&t.root, &b, "bg", "test", leader.id()).unwrap();
    assert_eq!(t.call("company-b", "bg", "Read", "a/to-b/price.md"), None);
    let env = hook::HookEnv { session: Some("company-b"), run: Some("bg"), state_dir: Some(&state), ..Default::default() };
    let payload = json!({"hook_event_name":"SessionEnd", "session_id":"bg", "cwd":t.p("b"), "reason":"normal"});
    assert_eq!(test_hook::pre_tool_use(&payload.to_string(), &env), None);
    leader.kill().unwrap();
    leader.wait().unwrap();
    life::sweep(&t.root, &b, Some(&state)).unwrap();
    let held = t.call("company-c", "rc", "Read", "b/to-c/clean");
    t.w("b/to-c/late", "last write");
    writer.kill().unwrap();
    writer.wait().unwrap();
    assert!(held.unwrap().contains("bg"));
    assert!(life::sweep(&t.root, &b, Some(&t.p("wrong-state"))).is_err());
    assert!(t.call("company-c", "rc", "Read", "b/to-c/clean").is_some());
    assert!(life::sweep(&t.root, &b, Some(&state)).unwrap().is_empty());
    assert_eq!(life::run_info(&t.root, "bg").unwrap().unwrap().reason.as_deref(), Some("normal"));
    assert_eq!(t.call("company-c", "rc", "Read", "b/to-c/clean"), None);
    assert!(t.call("company-c", "rc", "Read", "b/to-c/late").is_some());
}

#[path = "support/hook.rs"]
mod test_hook;
