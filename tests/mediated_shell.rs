//! The mediated shell: an agent whose own shell is refused (Antigravity, Grok) gets cpt's
//! box as a shell through the cpt MCP server; an agent with a shell cpt writes the rules
//! of (Claude Code) does not.
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::unix::process::CommandExt;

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
        terminals: Default::default(),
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
    let (err, out) =
        call(&s, "shell", json!({"command": "cat hello.txt; echo ---; cat ../a/secret.txt 2>&1; echo ---; echo x > work/from-shell.txt && echo wrote"}));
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
        cedar: Some(
            r#"@id("no-shell") @reason("no shell this week")
            forbid (principal, action == Cpt::Action::"tool", resource) when { context.shell };"#
                .into(),
        ),
        store: None,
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

#[test]
fn a_terminal_keeps_running_asks_and_answers_in_the_box() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
    let t = tree("agy");
    let s = server(&t);
    let names = list(&s);
    for n in ["terminal_start", "terminal_write", "terminal_read", "terminal_stop", "terminal_list"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
    }
    // A program that asks, on a terminal: it sees one, and answers what is typed.
    let script = r#"[ -t 0 ] && echo on-a-terminal; while printf 'name? '; read n; do [ "$n" = quit ] && exit 3; echo "hello $n"; cat ../a/secret.txt 2>/dev/null || echo hidden; echo "$n" >> work/names.txt; done"#;
    let (err, out) = call(&s, "terminal_start", json!({ "command": script, "until": "name?", "wait_seconds": 10 }));
    assert!(!err, "{out}");
    assert!(out.contains("terminal t1 started") && out.contains("on-a-terminal") && out.contains("name?"), "{out}");
    let (err, out) = call(&s, "terminal_write", json!({ "id": "t1", "text": "qzwalter", "until": "name?", "wait_seconds": 10 }));
    assert!(!err, "{out}");
    assert!(out.contains("hello qzwalter") && out.contains("hidden") && !out.contains("company-a secret"), "the same box as shell: {out}");
    assert!(!out.contains('\u{1b}') && !out.contains('\r'), "clean text: {out:?}");
    assert_eq!(std::fs::read_to_string(t.root.join("b/work/names.txt")).unwrap(), "qzwalter\n");
    let (_, out) = call(&s, "terminal_list", json!({}));
    assert!(out.contains("t1: running"), "{out}");
    let (_, out) = call(&s, "terminal_write", json!({ "id": "t1", "text": "quit", "wait_seconds": 3 }));
    assert!(out.contains("ended, exit 3"), "{out}");
    assert!(call(&s, "terminal_write", json!({ "id": "t1", "text": "again" })).0, "an ended terminal takes nothing");
    call(&s, "terminal_stop", json!({ "id": "t1" }));
    assert!(call(&s, "terminal_read", json!({ "id": "t1" })).0, "a stopped terminal is gone");

    // Stopping ends what it started in the background too.
    let marker = t.root.join("b/work/alive");
    let (_, out) = call(
        &s,
        "terminal_start",
        json!({ "command": "(while true; do touch work/alive; sleep 0.1; done) & echo started; wait", "until": "started", "wait_seconds": 10 }),
    );
    let id = if out.contains("terminal t2") { "t2" } else { panic!("{out}") };
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(marker.exists());
    call(&s, "terminal_stop", json!({ "id": id }));
    std::fs::remove_file(&marker).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!marker.exists(), "the background loop ended with its terminal");

    // At most four open.
    for _ in 0..4 {
        assert!(!call(&s, "terminal_start", json!({ "command": "sleep 60", "wait_seconds": 0 })).0);
    }
    let (err, out) = call(&s, "terminal_start", json!({ "command": "sleep 60", "wait_seconds": 0 }));
    assert!(err && out.contains("4 terminals"), "{out}");

    // Recorded by hash: start, each input, the end; never the text itself.
    let log = std::fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    let events: Vec<&str> = log.lines().filter(|l| l.contains("\"tool\":\"terminal\"")).collect();
    assert!(
        events.iter().any(|l| l.contains("\"started\"")) && events.iter().any(|l| l.contains("\"input\"")) && events.iter().any(|l| l.contains("\"stopped\"")),
        "{log}"
    );
    assert!(!log.contains("qzwalter"), "what is typed is recorded by hash only");
}

#[test]
fn the_gate_is_asked_of_what_is_typed_into_a_terminal() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
    let t = tree("agy");
    let gate = cpt::gate::Gate {
        command: Vec::new(),
        timeout_ms: 5000,
        points: vec!["tool".into()],
        cedar: Some(
            r#"@id("no-shell") @reason("no shell this week")
            forbid (principal, action == Cpt::Action::"tool", resource) when { context.shell };"#
                .into(),
        ),
        store: None,
    };
    let more: serde_json::Map<String, Value> = [("gate".to_owned(), json!(gate))].into_iter().collect();
    cpt::life::start_with(&t.root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", "agy", 99999990, more).unwrap();
    let s = server(&t);
    let (err, out) = call(&s, "terminal_start", json!({ "command": "sh" }));
    assert!(err && out.contains("no shell this week"), "{out}");
    assert!(call(&s, "terminal_write", json!({ "id": "t1", "text": "ls" })).1.contains("no shell this week"));
}

#[test]
fn claude_gets_no_terminal_either() {
    let t = tree("claude");
    let s = server(&t);
    assert!(!list(&s).iter().any(|n| n.starts_with("terminal_")));
    assert!(call(&s, "terminal_start", json!({ "command": "sh" })).0);
}

#[test]
fn a_terminal_takes_ctrl_c_and_never_holds_the_server_up() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
    let t = tree("agy");
    let s = server(&t);
    // Its pseudo-terminal is its controlling terminal: Ctrl-C reaches it.
    let (_, out) = call(
        &s,
        "terminal_start",
        json!({ "command": "trap 'echo got-int; exit 7' INT; echo ready; while :; do sleep 0.1; done", "until": "ready", "wait_seconds": 10 }),
    );
    assert!(out.contains("ready"), "{out}");
    let (_, out) = call(&s, "terminal_write", json!({ "id": "t1", "text": "\u{3}", "enter": false, "until": "got-int", "wait_seconds": 10 }));
    assert!(out.contains("got-int"), "{out}");
    // A program that never reads: typing fills its queue, and says so, without waiting.
    call(&s, "terminal_start", json!({ "command": "stty raw -echo; echo raw; exec sleep 60", "until": "raw", "wait_seconds": 10 }));
    let started = std::time::Instant::now();
    let chunk = "x".repeat(30 * 1024);
    let mut refused = None;
    for _ in 0..64 {
        let (err, out) = call(&s, "terminal_write", json!({ "id": "t2", "text": chunk, "enter": false, "wait_seconds": 0 }));
        if err {
            refused = Some(out);
            break;
        }
    }
    assert!(refused.as_deref().is_some_and(|o| o.contains("not reading")), "{refused:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "no write held the server");
    assert!(!call(&s, "terminal_list", json!({})).0, "the server still answers");
}

#[test]
fn a_boxed_command_has_no_terminal_of_the_persons() {
    if cpt::platform::Os::host() != cpt::platform::Os::Darwin {
        return;
    }
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
    let t = tree("agy");
    let s = server(&t);
    // Its own session: /dev/tty is nobody's (TIOCSTI into the person's terminal is not possible).
    let (_, out) = call(
        &s,
        "shell",
        json!({ "command": "if : </dev/tty 2>/dev/null; then echo has-tty; else echo no-tty; fi; [ \"$(ps -o sess= -p $$)\" = \"$(ps -o sess= -p $PPID)\" ] && echo same-session || echo own-session" }),
    );
    assert!(out.contains("no-tty"), "{out}");
}

#[cfg(unix)]
#[test]
fn the_watcher_ends_the_group_when_its_starter_is_gone() {
    // A starter that goes away, and a group with the watcher and a long sleep in it.
    let mut starter = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let mut group = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("( '{}' __watch {} 60 ) & exec sleep 60", env!("CARGO_BIN_EXE_cpt"), starter.id())])
        .process_group(0)
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert!(group.try_wait().unwrap().is_none(), "runs while its starter does");
    starter.kill().unwrap();
    starter.wait().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while group.try_wait().unwrap().is_none() {
        assert!(std::time::Instant::now() < until, "the group outlived its starter");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
fn every_tool_description_reads_as_one_sentence_run() {
    let t = tree("agy");
    let s = server(&t);
    let r = s.handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
    for tool in r["result"]["tools"].as_array().unwrap() {
        let d = tool["description"].as_str().unwrap_or_default();
        assert!(!d.contains("  "), "{}: a run of spaces: {d}", tool["name"]);
    }
}
