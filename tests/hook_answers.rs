//! The bytes each agent's hook prints, now that the adapters say them: a refusal, a
//! session stopped at its start, and the refusal's reason read back. What is decided stays
//! cpt's; only the way it is said is the adapter's (see `the_stop_hook_*` in mail.rs for
//! `Stop`).
use cpt::adapter::{by_name, Adapter, HookOut, Launch, Reach, Rules};
use cpt::hook::{self, HookEnv};
use serde_json::json;
use std::path::Path;
#[path = "support/tree.rs"]
mod tree;

/// A JSON string, escaped as serde_json writes it.
fn s(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

/// A start that cannot be checked stops the session: Claude Code's `continue: false` (which
/// Antigravity and the others read as it is), Cursor's own fields and exit 2.
#[test]
fn a_session_that_cannot_start_is_stopped_in_each_agents_terms() {
    let t = tree::Tree::new();
    t.write("b/.label.toml", "compartment = \"b\"\n");
    let cwd = t.root.join("b");
    // A compartment that is no name: the start cannot be pinned.
    let env = HookEnv { session: Some("Not A Name"), ..HookEnv::default() };
    let claude = json!({ "hook_event_name": "SessionStart", "cwd": cwd, "session_id": "c" }).to_string();
    let agy = json!({ "hookEventName": "SessionStart", "cwd": cwd, "conversationId": "c" }).to_string();
    let cursor = json!({ "hook_event_name": "sessionStart", "cwd": cwd }).to_string();
    for (name, input) in [("claude", &claude), ("codex", &claude), ("devin", &claude), ("grok", &claude), ("agy", &agy), ("cursor", &cursor)] {
        let out = hook::run(by_name(name).unwrap(), input, &env, &cwd);
        let why = out.stderr.clone().expect(name);
        assert!(why.starts_with("compartment check failed, refusing: "), "{name}: {why}");
        let said = format!("cpt stopped this session: {why}");
        let want = if name == "cursor" {
            HookOut { stdout: Some(format!(r#"{{"continue":false,"user_message":{}}}"#, s(&said))), stderr: Some(why), exit: 2 }
        } else {
            HookOut { stdout: Some(format!(r#"{{"continue":false,"stopReason":{}}}"#, s(&said))), stderr: Some(why), exit: 0 }
        };
        assert_eq!(out, want, "{name}");
    }
}

/// `cpt hook` answers one call in one process, and lists the tree's compartments once for it
/// (`HookEnv::scan`): the answer is the one a listing at every step gives.
#[test]
fn one_listing_of_the_tree_answers_a_whole_call() {
    let t = tree::Tree::new();
    t.write("b/.label.toml", "compartment = \"b\"\n");
    let cwd = t.root.join("b");
    let shell = json!({ "hook_event_name": "PreToolUse", "cwd": cwd, "session_id": "c", "tool_name": "Bash", "tool_input": { "command": "ls" } }).to_string();
    let plain = HookEnv { session: Some("b"), root: Some(&t.root), ..HookEnv::default() };
    let scan = hook::Scan::default();
    let once = HookEnv { scan: Some(&scan), ..plain };
    let first = hook::run(by_name("claude").unwrap(), &shell, &plain, &cwd);
    assert_eq!(hook::run(by_name("claude").unwrap(), &shell, &once, &cwd), first);
    // The listing is the call's: a caller that lives across a change to the tree passes none.
    t.write("other/.label.toml", "compartment = \"b\"\n");
    assert_eq!(hook::run(by_name("claude").unwrap(), &shell, &once, &cwd), first, "the call's one listing is used");
    assert_ne!(hook::run(by_name("claude").unwrap(), &shell, &plain, &cwd), first, "without one, the tree is listed again");
}

/// The look after a shell command (`PostToolUse`) uses the call's one listing too: the files
/// of a compartment nested in the session's are not the session's. A listing kept across a
/// change to the tree would take a compartment made since for the session's own files, so a
/// caller that lives across calls passes none.
#[test]
fn the_look_after_a_shell_command_uses_the_calls_listing() {
    let t = tree::Tree::new();
    t.write("b/.label.toml", "compartment = \"b\"\ninner = [\"in\"]\n");
    t.write("b/own.txt", "x");
    let cwd = t.root.join("b");
    let after = json!({ "hook_event_name": "PostToolUse", "cwd": cwd, "session_id": "c", "tool_name": "Bash", "tool_input": { "command": "ls" } }).to_string();
    let plain = HookEnv { session: Some("b"), root: Some(&t.root), run: Some("r1"), state_dir: Some(&t.state), ..HookEnv::default() };
    let scan = hook::Scan::default();
    let once = HookEnv { scan: Some(&scan), ..plain };
    let snapshot = || std::fs::read_to_string(t.state.join("snapshots/r1.json")).unwrap();
    let ok = |env: &HookEnv| assert_eq!(hook::run(by_name("claude").unwrap(), &after, env, &cwd).exit, 0);

    ok(&once);
    assert!(snapshot().contains("own.txt"));
    t.write("b/in/.label.toml", "compartment = \"in\"\n");
    t.write("b/in/theirs.txt", "y");
    t.write("b/more.txt", "z");
    ok(&plain);
    assert!(snapshot().contains("more.txt") && !snapshot().contains("theirs.txt"), "listed again: the nested compartment is left out");
    t.write("b/last.txt", "z");
    ok(&once);
    assert!(snapshot().contains("last.txt") && snapshot().contains("theirs.txt"), "the listing of the earlier call was used, as one call's must be");
}

/// A call that takes more than a fifth of its time limit leaves how long it took in the
/// tree's log, with which call it was; one within it, or with no limit known, leaves nothing.
#[test]
fn a_slow_call_says_how_long_it_took() {
    let t = tree::Tree::new();
    t.write("b/.label.toml", "compartment = \"b\"\n");
    let cwd = t.root.join("b");
    let shell = json!({ "hook_event_name": "PreToolUse", "cwd": cwd, "session_id": "c", "tool_name": "Bash", "tool_input": { "command": "ls" } }).to_string();
    let plain = HookEnv { session: Some("b"), root: Some(&t.root), run: Some("r1"), ..HookEnv::default() };
    let notes = || cpt::audit::read(&t.root, None, None).unwrap().into_iter().filter(|l| l["event"] == "slow-hook").collect::<Vec<_>>();
    let quick = hook::run(by_name("claude").unwrap(), &shell, &plain, &cwd);
    let roomy = HookEnv { limit: Some(std::time::Duration::from_secs(3600)), ..plain };
    assert_eq!(hook::run(by_name("claude").unwrap(), &shell, &roomy, &cwd), quick);
    assert!(notes().is_empty());
    // No call fits in a limit of nothing.
    let none = HookEnv { limit: Some(std::time::Duration::ZERO), ..plain };
    assert_eq!(hook::run(by_name("claude").unwrap(), &shell, &none, &cwd), quick, "the answer is the same");
    let n = notes();
    assert_eq!(n.len(), 1, "{n:?}");
    assert_eq!((n[0]["access"].as_str(), n[0]["hook_event"].as_str(), n[0]["hook_tool"].as_str()), (Some("note"), Some("PreToolUse"), Some("Bash")));
    assert_eq!((n[0]["run"].as_str(), n[0]["compartment"].as_str(), n[0]["limit_ms"].as_u64()), (Some("r1"), Some("b"), Some(0)));
    assert!(n[0]["took_ms"].is_u64());
}

/// A refused tool call, byte for byte: Claude Code's `hookSpecificOutput` (Codex's, Devin's
/// and Grok's too, as their adapters say it) and Antigravity's `decision: deny`, for a
/// payload in its own terms; the reason reads back from Claude Code's form.
#[test]
fn a_refused_call_is_said_in_each_agents_terms() {
    let t = tree::Tree::new();
    t.write("b/.label.toml", "compartment = \"b\"\n");
    let cwd = t.root.join("b");
    let env = HookEnv { session: Some("b"), ..HookEnv::default() };
    let claude = json!({ "hook_event_name": "PreToolUse", "cwd": cwd, "session_id": "c", "tool_name": "NoSuchTool", "tool_input": {} }).to_string();
    let out = hook::run(by_name("claude").unwrap(), &claude, &env, &cwd);
    let stdout = out.stdout.unwrap();
    let why = cpt::adapter::claude_denied_reason(&stdout).expect("refused");
    assert_eq!(
        stdout,
        format!(r#"{{"hookSpecificOutput":{{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":{}}}}}"#, s(&why))
    );
    assert_eq!((out.stderr, out.exit), (None, 0));
    assert_eq!(test_hook::pre_tool_use(&claude, &env), Some(stdout.clone()), "the Claude Code hook says the same");
    assert_eq!(cpt::adapter::claude_denied_reason(r#"{"decision":"block"}"#), None);

    let agy = json!({ "hookEventName": "PreToolUse", "cwd": cwd, "conversationId": "c", "toolCall": { "name": "no_such_tool", "args": {} } }).to_string();
    let out = hook::run(by_name("agy").unwrap(), &agy, &env, &cwd);
    let why = out.stderr.clone().expect("refused");
    assert_eq!(out, HookOut { stdout: Some(format!(r#"{{"decision":"deny","reason":{}}}"#, s(&why))), stderr: Some(why), exit: 0 });
    // Read by the Claude adapter, the same payload names no tool: refused all the same.
    let out = hook::run(by_name("claude").unwrap(), &agy, &env, &cwd);
    let why = cpt::adapter::claude_denied_reason(&out.stdout.unwrap()).unwrap();
    assert!(why.contains("missing tool_name and hook_event_name") && why.contains("rebuild it from adapters/builtin-wasm"), "{why}");
    // A payload that names its event but no tool is refused without the rebuild hint.
    let no_tool = json!({ "hook_event_name": "PreToolUse", "cwd": cwd, "session_id": "c" }).to_string();
    let why = cpt::adapter::claude_denied_reason(&hook::run(by_name("claude").unwrap(), &no_tool, &env, &cwd).stdout.unwrap()).unwrap();
    assert!(why.ends_with("missing tool_name"), "{why}");
}

/// An adapter that panics while translating or rendering. A panic must still be a refusal:
/// agents can read a crashed hook as no answer and run the tool.
#[derive(Debug)]
struct PanicAdapter {
    inner: cpt::adapter::builtin::claude::Claude,
    translate: bool,
    render: bool,
}

impl Adapter for PanicAdapter {
    fn describe(&self) -> cpt::adapter::Describe {
        self.inner.describe()
    }
    fn launch(&self, rules: &Rules) -> Result<Launch, String> {
        self.inner.launch(rules)
    }
    fn classify(&self, tool: &str, input: &serde_json::Value, cwd: &Path) -> Result<Reach, String> {
        self.inner.classify(tool, input, cwd)
    }
    fn render(&self, deny: Option<&str>) -> HookOut {
        if self.render {
            panic!("render panic")
        }
        self.inner.render(deny)
    }
    fn translate_hook(&self, payload: &mut serde_json::Value) {
        if self.translate {
            panic!("translate panic")
        }
        self.inner.translate_hook(payload)
    }
}

#[test]
fn an_adapter_panic_is_a_refusal_not_a_crash() {
    let input = json!({ "hook_event_name": "PreToolUse", "cwd": "/tmp", "session_id": "c", "tool_name": "NoSuchTool", "tool_input": {} }).to_string();
    for (translate, render) in [(true, false), (false, true)] {
        let adapter = PanicAdapter { inner: cpt::adapter::builtin::claude::Claude, translate, render };
        let out = hook::run(&adapter, &input, &HookEnv::default(), Path::new("/tmp"));
        assert_eq!(out.stderr.as_deref(), Some("compartment check crashed, refusing"));
        assert_eq!(out.exit, 2);
        assert_eq!(out.stdout.as_deref(), Some(cpt::adapter::fallback_deny("compartment check crashed, refusing").as_str()));
    }
}

#[path = "support/hook.rs"]
mod test_hook;

/// A path written as a URL (`file:///x`) names a file outside the session's folder to an
/// agent that opens URLs, and a file inside it to a check that joins it to the folder: every
/// agent's call is refused, whoever opens it how.
#[test]
fn a_path_written_as_a_url_is_refused_for_every_agent() {
    let t = tree::Tree::new();
    t.write("a/.label.toml", "compartment = \"a\"\n").write("a/x.txt", "A's");
    t.write("b/.label.toml", "compartment = \"b\"\n").write("b/in.txt", "B's").write("b/note:1.txt", "B's");
    let cwd = t.root.join("b");
    let env = HookEnv { session: Some("b"), root: Some(&t.root), ..HookEnv::default() };
    let call = |agent: &str, tool: &str, input: serde_json::Value| {
        let payload = if agent == "agy" {
            json!({ "hookEventName": "PreToolUse", "cwd": cwd, "conversationId": "c", "toolCall": { "name": tool, "args": input } })
        } else {
            let event = if agent == "cursor" { "preToolUse" } else { "PreToolUse" };
            json!({ "hook_event_name": event, "cwd": cwd, "session_id": "c", "tool_name": tool, "tool_input": input })
        };
        let out = hook::run(by_name(agent).unwrap(), &payload.to_string(), &env, &cwd);
        format!("{} {}", out.stdout.unwrap_or_default(), out.stderr.unwrap_or_default())
    };
    let a = t.root.join("a/x.txt").display().to_string();
    let urls =
        [format!("file://{a}"), format!("file:{a}"), format!("FILE://{a}"), format!(" file://{a}"), "file:x.txt".to_owned(), format!("vscode-remote://h{a}")];
    let key = |agent: &str| match agent {
        "agy" => "AbsolutePath",
        "claude" | "devin" => "file_path",
        _ => "path",
    };
    for (agent, tool) in
        [("claude", "Read"), ("claude", "Write"), ("devin", "read"), ("grok", "Read"), ("grok", "StrReplace"), ("cursor", "Read"), ("agy", "view_file")]
    {
        for url in &urls {
            let said = call(agent, tool, json!({ key(agent): url }));
            assert!(said.contains("is a URL, not a path"), "{agent} {tool} {url}: {said}");
        }
        // A name with a colon in it is a file's.
        for own in ["in.txt", "note:1.txt"] {
            let said = call(agent, tool, json!({ key(agent): own }));
            assert!(!said.contains("is a URL"), "{agent} {tool} {own}: {said}");
        }
    }
    let said = call("codex", "apply_patch", json!({ "command": format!("*** Begin Patch\n*** Add File: file://{a}\n+x\n*** End Patch") }));
    assert!(said.contains("is a URL, not a path"), "codex: {said}");
    // The folder a search starts in, too.
    let said = call("grok", "Grep", json!({ "pattern": "x", "path": format!("file://{}", t.root.join("a").display()) }));
    assert!(said.contains("is a URL, not a path"), "{said}");
    assert_eq!(call("grok", "Read", json!({ "path": "in.txt" })).trim(), "", "its own file is read");
}
