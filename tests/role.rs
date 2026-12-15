//! A role of a label narrows what a session started as it may do.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const LABEL_B: &str = r#"compartment = "company-b"
allow = ["claude", "cloud-ocr", "web"]

[role.reviewer]
connections = []
write = ["work/review"]
shell = false
instructions = "roles/reviewer.md"

[role.reader]
write = []
shell = false

[role.implementer]
connections = ["web"]
"#;

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Tree {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        let t = Tree { _tmp: tmp, root };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", "compartment = \"company-a\"\n");
        t.w("a/to-b/price.md", "A's prices");
        t.w("b/.label.toml", LABEL_B);
        t.w("b/roles/reviewer.md", "Check the proposal against the brief. Write findings only.");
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
    /// One call of session `sid` in company-b as `role`; `Some(reason)` if denied.
    fn call(&self, role: Option<&str>, sid: &str, event: &str, tool: &str, input: Value) -> Option<String> {
        let payload = json!({
            "cwd": self.p("b"), "session_id": sid, "hook_event_name": event, "tool_name": tool, "tool_input": input,
        });
        let env = hook::HookEnv { session: Some("company-b"), role, ..Default::default() };
        let out = test_hook::pre_tool_use(&payload.to_string(), &env)?;
        let v: Value = serde_json::from_str(&out).unwrap();
        Some(v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap_or(&out).to_owned())
    }
    fn file(&self, role: Option<&str>, tool: &str, rel: &str) -> Option<String> {
        self.call(role, "s1", "PreToolUse", tool, json!({ "file_path": self.p(rel) }))
    }
}

#[test]
fn a_role_writes_only_in_its_folders_and_reads_as_the_label_allows() {
    let t = Tree::new();
    let r = Some("reviewer");
    assert_eq!(t.file(r, "Write", "b/work/review/findings.md"), None);
    let no = t.file(r, "Write", "b/proposal.md").expect("outside its folders");
    assert!(no.contains("writes only in work/review"), "{no}");
    assert!(t.file(r, "Edit", "b/work/reviewed-too.md").is_some(), "a sibling of the folder is outside it");
    assert_eq!(t.file(r, "Read", "b/proposal.md"), None, "reading is the label's");
    assert_eq!(t.file(r, "Read", "a/to-b/price.md"), None, "agreements hold for a role");
    let no = t.file(Some("reader"), "Write", "b/work/x.md").expect("reads only");
    assert!(no.contains("reads only"), "{no}");
    // Without a role, the label alone.
    assert_eq!(t.file(None, "Write", "b/proposal.md"), None);
}

#[test]
fn a_role_without_a_shell_or_a_connection_is_refused_them() {
    let t = Tree::new();
    let bash = json!({ "command": "ls" });
    let no = t.call(Some("reviewer"), "s1", "PreToolUse", "Bash", bash.clone()).expect("no shell");
    assert!(no.contains("has no shell"), "{no}");
    assert_eq!(t.call(Some("implementer"), "s1", "PreToolUse", "Bash", bash.clone()), None);
    assert_eq!(t.call(None, "s1", "PreToolUse", "Bash", bash), None);

    let fetch = json!({ "url": "https://example.com" });
    let no = t.call(Some("reviewer"), "s1", "PreToolUse", "WebFetch", fetch.clone()).expect("not its connection");
    assert!(no.contains("the role 'reviewer' does not use 'web'"), "{no}");
    assert_eq!(t.call(Some("implementer"), "s1", "PreToolUse", "WebFetch", fetch.clone()), None);
    let ocr = t.call(Some("implementer"), "s1", "PreToolUse", "mcp__cloud-ocr__scan", json!({})).expect("not in the role's list");
    assert!(ocr.contains("does not use 'cloud-ocr'"), "{ocr}");
    // A role the label does not have: refused.
    assert!(t.call(Some("nobody"), "s1", "PreToolUse", "WebFetch", fetch).is_some());
}

#[test]
fn a_role_narrows_the_label_and_never_widens_it() {
    let bad = |role: &str| label::Label::parse(&format!("compartment = \"x\"\nallow = [\"claude\"]\n\n[role.r]\n{role}\n")).unwrap_err();
    assert!(bad("llms = [\"codex\"]").contains("never widens"));
    assert!(bad("connections = [\"gmail\"]").contains("never widens"));
    assert!(bad("write = [\"../other\"]").contains("without '..'"));
    assert!(bad("write = [\"/etc\"]").contains("without '..'"));
    assert!(bad("write = [\"work\"]").contains("shell = false"));
    assert!(bad("instructions = \"../x.md\"").contains("without '..'"));
    assert!(label::Label::parse("compartment = \"x\"\n[role.\"Bad Name\"]\n").unwrap_err().contains("lowercase"));
    assert!(label::Label::parse("compartment = \"x\"\n[role.r]\nsudo = true\n").is_err(), "unknown keys");
}

fn plan(t: &Tree, role: Option<&str>) -> Result<run::Plan, cpt::CptError> {
    let c = connect::Connections::default();
    let home = t.root.parent().unwrap().join("home");
    let cwd = t.p("b");
    run::plan(&run::Input {
        role,
        cwd: &cwd,
        cpt_exe: Path::new("/bin/cpt"),
        home: &home,
        today: "2026-12-06",
        run_id: "run-1",
        connections: &c,
        llm: None,
        model: None,
        effort: None,
        pass_env: &[],
        agents: Path::new("/state/agents"),
        config_dir: Path::new("/config"),
    })
}

#[test]
fn cpt_run_starts_a_session_as_a_role() {
    let t = Tree::new();
    // Only names connections.toml defines by default.
    let label_b = LABEL_B.replace("\"cloud-ocr\", ", "");
    t.w("b/.label.toml", &label_b);
    let p = plan(&t, Some("reviewer")).unwrap();
    assert!(p.env.iter().any(|(k, v)| k == label::ROLE_ENV && v == "reviewer"), "the hook learns the role");
    assert_eq!(p.mcp["mcpServers"]["cpt"]["env"][label::ROLE_ENV], "reviewer", "so does cpt's MCP server");
    assert!(p.notes.iter().any(|n| n.contains("writes only in work/review")), "{:?}", p.notes);
    assert!(p.notes.iter().any(|n| n.contains("shell:      none")), "{:?}", p.notes);
    let e = plan(&t, Some("nobody")).unwrap_err();
    assert!(e.message.contains("has no role 'nobody'") && e.message.contains("reviewer"), "{e}");
    // A role whose LLM list leaves none: no LLM to start.
    t.w("b/.label.toml", &format!("{label_b}\n[role.offline]\nllms = []\n"));
    assert!(plan(&t, Some("offline")).unwrap_err().message.contains("allows no LLM"));
}

#[test]
fn the_role_instructions_come_with_cpt_and_carry_their_origin() {
    let t = Tree::new();
    // A session read A's prices and wrote them into the role's instructions.
    assert_eq!(t.file(None, "Read", "a/to-b/price.md"), None);
    assert_eq!(t.file(None, "Write", "b/roles/reviewer.md"), None);
    fs::write(t.p("b/roles/reviewer.md"), "Check against A's prices.").unwrap();

    let server = mcp::Server {
        session: Some(CompartmentId::new("company-b").unwrap()),
        run: Some("run-r".into()),
        cwd: t.p("b"),
        config_dir: None,
        state_dir: t.root.parent().unwrap().join("state"),
        peer_of: None,
        role: Some("reviewer".into()),
        talks: Default::default(),
        terminals: Default::default(),
    };
    let search =
        server.handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search","arguments":{"path":"roles","query":"prices"}}})).unwrap();
    assert!(search.to_string().contains("prices"), "{search}");
    let sources = origin::of_session(&t.root, "run-r").unwrap();
    assert!(sources.iter().any(|s| s.agreement == "nda-ab"));
    let init = server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })).unwrap();
    let text = init["result"]["instructions"].as_str().unwrap();
    assert!(text.contains("cpt search") && text.contains("role 'reviewer'") && text.contains("Check against A's prices."), "{text}");

    // A session started as the role has A's information in its context from the start.
    assert_eq!(t.call(Some("reviewer"), "s2", "SessionStart", "", json!({})), None);
    assert_eq!(t.call(Some("reviewer"), "s2", "PreToolUse", "Write", json!({ "file_path": t.p("b/work/review/f.md") })), None);
    let last = audit::read(&t.root, None, Some(1)).unwrap().remove(0);
    assert_eq!(last["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]));
}

#[test]
fn a_scoped_launch_stays_read_only_after_a_label_change() {
    let t = Tree::new();
    let id = CompartmentId::new("company-b").unwrap();
    let run = "run-1-2";
    let label = "compartment = \"company-b\"\nallow = [\"claude\"]";
    t.w("b/.label.toml", &format!("{label}\n[role.limited]\nwrite=[]\nshell=false\nconnections=[]\ndevices=[]\nsubagents=false\n"));
    let p = plan(&t, Some("read-only:company-b:limited")).unwrap();
    assert!(p.scoped_read_only);
    let more = json!({"role":p.role,"scoped_read_only":p.scoped_read_only});
    life::start_with(&t.root, &id, run, "claude", std::process::id(), more.as_object().unwrap().clone()).unwrap();
    t.w("b/.label.toml", &format!("{label}\n[role.limited]\n"));
    let env = hook::HookEnv { session: Some("company-b"), role: Some("limited"), run: Some(run), root: Some(&t.root), ..Default::default() };
    for tool in ["Read", "Write", "Bash", "Task"] {
        let request = json!({"cwd":t.p("b"),"session_id":"s","hook_event_name":"PreToolUse","tool_name":tool,
            "tool_input":{"file_path":t.p("b/work/check.md"),"command":"pwd"}});
        let denial = test_hook::pre_tool_use(&request.to_string(), &env);
        assert_eq!(denial.is_none(), tool == "Read", "{tool}: {denial:?}");
    }
    assert_eq!(ask::facts(&t.root, run).unwrap().denied.len(), 3);
}

#[path = "support/hook.rs"]
mod test_hook;
