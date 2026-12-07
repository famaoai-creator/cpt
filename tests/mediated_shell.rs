//! The mediated shell: an agent whose own shell is refused (Antigravity, Grok) gets cpt's
//! box as a shell through the cpt MCP server; an agent with a shell cpt writes the rules
//! of (Claude Code) does not.
use serde_json::{json, Value};

struct Tree {
    _t: tempfile::TempDir,
    root: std::path::PathBuf,
    config: std::path::PathBuf,
    state: std::path::PathBuf,
}

fn tree(llm: &str) -> Tree {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (root, config, state) = (base.join("work"), base.join("cfg"), base.join("state"));
    std::fs::create_dir_all(root.join("b/work")).unwrap();
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    std::fs::write(root.join("b/.label.toml"), format!("compartment = \"company-b\"\nallow = [\"{llm}\"]\n")).unwrap();
    std::fs::write(root.join("a/.label.toml"), "compartment = \"company-a\"\nallow = []\n").unwrap();
    std::fs::write(root.join("a/secret.txt"), "company-a secret").unwrap();
    std::fs::write(root.join("b/hello.txt"), "hello-in-b").unwrap();
    cpt::life::start_with(&root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", llm, 99999990, Default::default()).unwrap();
    Tree { root, config, state, _t: t }
}

fn server(t: &Tree) -> cpt::mcp::Server {
    cpt::mcp::Server {
        session: Some(cpt::CompartmentId::new("company-b").unwrap()),
        run: Some("r1".into()),
        cwd: t.root.join("b"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
    }
}

fn list(server: &cpt::mcp::Server) -> Vec<String> {
    let r = server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
    r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}

fn call(server: &cpt::mcp::Server, name: &str, args: Value) -> (bool, String) {
    let r = server.handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
    (r["result"]["isError"] == true, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

#[test]
fn agy_gets_the_mediated_shell_and_it_runs_in_the_box() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
    let t = tree("agy");
    let s = server(&t);
    assert!(list(&s).iter().any(|n| n == "shell"), "agy sees the shell tool: {:?}", list(&s));
    // Reads its own folder, writes in work/, cannot read company-a.
    let (err, out) = call(&s, "shell", json!({"command": "cat hello.txt; echo ---; cat ../a/secret.txt 2>&1; echo ---; echo x > work/from-shell.txt && echo wrote"}));
    assert!(!err, "{out}");
    assert!(out.contains("hello-in-b"), "{out}");
    assert!(!out.contains("company-a secret"), "the box hides company-a: {out}");
    assert!(out.contains("wrote"), "{out}");
    assert_eq!(std::fs::read_to_string(t.root.join("b/work/from-shell.txt")).unwrap(), "x\n");
    // And the run is in the audit log.
    let text = std::fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    assert!(text.lines().any(|l| l.contains("\"boxed\"")), "the boxed run is recorded: {text}");
    // The egress posture is stated in the answer.
    assert!(out.contains("network: closed"), "no hosts allowed, so no door: {out}");
}

#[test]
fn claude_does_not_get_a_second_shell() {
    let t = tree("claude");
    let s = server(&t);
    assert!(!list(&s).iter().any(|n| n == "shell"), "claude keeps its own shell only: {:?}", list(&s));
    let (err, out) = call(&s, "shell", json!({"command": "echo hi"}));
    assert!(err, "the tool exists only where it is mediated: {out}");
}

#[test]
fn the_gate_can_refuse_the_mediated_shell() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    let t = tree("agy");
    // A launch whose gate refuses shell commands outright, as cpt run writes it into the record.
    let gate = cpt::gate::Gate {
        command: Vec::new(),
        timeout_ms: 5000,
        points: vec!["tool".into()],
        cedar: Some(r#"@id("no-shell") @reason("no shell this week")
            forbid (principal, action == Cpt::Action::"tool", resource) when { context.shell };"#.into()),
    };
    let more: serde_json::Map<String, Value> = [("gate".to_owned(), json!(gate))].into_iter().collect();
    cpt::life::start_with(&t.root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", "agy", 99999990, more).unwrap();
    let s = server(&t);
    let (err, out) = call(&s, "shell", json!({"command": "echo gate-test"}));
    assert!(err, "the gate refuses: {out}");
    assert!(out.contains("no shell this week"), "{out}");
    // And nothing ran: no boxed event in the log.
    let text = std::fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    assert!(!text.lines().any(|l| l.contains("\"boxed\"")), "nothing ran: {text}");
}

#[test]
fn a_shell_command_times_out() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
    let t = tree("agy");
    let s = server(&t);
    let started = std::time::Instant::now();
    let (err, out) = call(&s, "shell", json!({"command": "sleep 30", "timeout_seconds": 1}));
    let _ = (err, out);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "the command was killed, not waited out");
}
