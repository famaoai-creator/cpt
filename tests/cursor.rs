//! The Cursor Agent adapter: what it writes for a launch, what each tool reaches, how its
//! payloads are read, and how its hooks answer.
use cpt::adapter::builtin::cursor::Cursor;
use cpt::adapter::{check_describe, Access, Adapter, Reach, Rules};
use serde_json::{json, Value};
use std::path::Path;

fn rules() -> Rules {
    let mut servers = serde_json::Map::new();
    servers.insert("cpt".into(), json!({ "command": "/bin/cpt", "args": ["mcp"], "env": { "CPT_SESSION": "b" } }));
    servers.insert("gmail".into(), json!({ "url": "https://mail.example/mcp" }));
    Rules {
        compartment: "b".into(),
        run: "run-1-1".into(),
        root: "/t".into(),
        dir: "/t/b".into(),
        agent_home: "/s/agents/b.cursor".into(),
        hook_command: "'/bin/cpt' hook cursor".into(),
        hook_env: vec![("CPT_SESSION".into(), "b".into())],
        hidden: vec!["/t/a".into()],
        read_only: vec!["/t/b/inbox".into()],
        servers,
        model: Some("composer-2.5".into()),
        ..Rules::default()
    }
}

fn file(l: &cpt::adapter::Launch, name: &str) -> Value {
    let text = l.files.iter().find(|(p, _)| p.ends_with(name)).map(|(_, t)| t.clone()).unwrap_or_else(|| panic!("no {name}"));
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_cursor_launch_writes_its_own_hooks_servers_and_permissions() {
    let l = Cursor.launch(&rules()).unwrap();
    let hooks = file(&l, "/.cursor/hooks.json");
    assert_eq!(hooks["version"], 1);
    for event in ["sessionStart", "sessionEnd", "preToolUse", "beforeMCPExecution", "stop"] {
        let h = &hooks["hooks"][event][0];
        assert_eq!(h["command"], "CPT_SESSION='b' '/bin/cpt' hook cursor", "{event}");
        assert_eq!(h["failClosed"], true, "{event}: a hook that cannot run stops the call");
    }
    assert!(hooks["hooks"].get("beforeShellExecution").is_none(), "the shell is refused in preToolUse");
    let mcp = file(&l, "/.cursor/mcp.json");
    assert_eq!(mcp["mcpServers"]["cpt"]["command"], "/bin/cpt");
    assert_eq!(mcp["mcpServers"]["gmail"]["url"], "https://mail.example/mcp");
    let cli = file(&l, "/.cursor/cli-config.json");
    let deny: Vec<&str> = cli["permissions"]["deny"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for d in ["Shell(*)", "Read(/t/a/**)", "Write(/t/a/**)", "Write(/t/b/inbox/**)", "Write(/t/b/**/.cursor/**)", "Write(/t/b/**/.claude/**)"] {
        assert!(deny.contains(&d), "{d} in {deny:?}");
    }
    assert_eq!(cli["sandbox"]["mode"], "disabled");
    assert_eq!(l.files.len(), 3, "its three files and nothing else");
}

#[test]
fn a_cursor_launch_keeps_its_home_and_config_in_the_compartment() {
    let l = Cursor.launch(&rules()).unwrap();
    let env: std::collections::BTreeMap<_, _> = l.env.iter().cloned().collect();
    assert_eq!(env["HOME"], "/s/agents/b.cursor");
    assert_eq!(env["CURSOR_CONFIG_DIR"], "/s/agents/b.cursor/.cursor");
    assert_eq!(l.args, ["--force", "--trust", "--approve-mcps", "--model", "composer-2.5"]);
    assert!(l.notes.iter().any(|n| n.contains("cpt run --llm cursor -- login")), "the first sign-in is said");
}

#[test]
fn cursor_refuses_an_effort_and_the_flags_that_would_leave_the_rules() {
    let mut r = rules();
    r.effort = Some("high".into());
    assert!(Cursor.launch(&r).unwrap_err().contains("takes no effort"));
    let d = Cursor.describe();
    for f in ["--force", "--model", "--trust", "--sandbox", "--workspace", "--yolo"] {
        assert!(d.refusals.flags.iter().any(|x| x == f), "{f}");
    }
    assert!(!d.refusals.subcommands.iter().any(|s| s == "login"), "signing in stays allowed");
    assert_eq!(d.refusals.ask_only, ["acp"]);
    assert_eq!(Cursor.ask(None), Some((vec!["acp".to_owned()], cpt::adapter::AskProtocol::Acp)));
    assert!(d.refusals.project_files.iter().any(|f| f == ".cursor/hooks.json"));
}

#[test]
fn cursor_describes_itself_as_a_valid_built_in_adapter() {
    let d = Cursor.describe();
    assert_eq!((d.name.as_str(), d.program.as_str(), d.program_var.as_str()), ("cursor", "cursor-agent", "CPT_CURSOR"));
    check_describe(&d, true).unwrap();
    assert!(d.reserved_settings.iter().any(|s| s == "hooks"));
}

#[test]
fn a_file_tool_reaches_the_path_it_names() {
    let cwd = Path::new("/t/b");
    assert_eq!(Cursor.classify("Read", &json!({"file_path": "/t/a/x"}), cwd).unwrap(), Reach::Files(vec![(Access::Read, "/t/a/x".into())]));
    assert_eq!(Cursor.classify("Write", &json!({"file_path": "/t/b/out.md"}), cwd).unwrap(), Reach::Files(vec![(Access::Write, "/t/b/out.md".into())]));
    assert_eq!(Cursor.classify("StrReplace", &json!({"path": "/t/b/x"}), cwd).unwrap(), Reach::Files(vec![(Access::Write, "/t/b/x".into())]));
    assert!(Cursor.classify("Read", &json!({}), cwd).is_err(), "a read with no path is refused");
    assert_eq!(Cursor.classify("Grep", &json!({}), cwd).unwrap(), Reach::Files(vec![(Access::Read, "/t/b".into())]));
}

#[test]
fn the_shell_subagents_and_unknown_tools_are_refused_and_web_is_the_web_connection() {
    let cwd = Path::new("/t/b");
    assert!(matches!(Cursor.classify("Shell", &json!({"command": "ls"}), cwd).unwrap(), Reach::Refuse(_)));
    assert!(matches!(Cursor.classify("Task", &json!({}), cwd).unwrap(), Reach::Refuse(_)));
    assert_eq!(Cursor.classify("Mystery", &json!({}), cwd).unwrap(), Reach::Unknown);
    assert_eq!(Cursor.classify("WebFetch", &json!({}), cwd).unwrap(), Reach::Connection("web".into()));
    assert_eq!(Cursor.classify("TodoWrite", &json!({}), cwd).unwrap(), Reach::Inside);
}

#[test]
fn an_mcp_call_reaches_its_server_and_cpts_own_tools_stay_inside() {
    let cwd = Path::new("/t/b");
    assert_eq!(Cursor.classify("mcp__gmail__search", &json!({}), cwd).unwrap(), Reach::Connection("gmail".into()));
    assert_eq!(Cursor.classify("mcp__cpt__read", &json!({}), cwd).unwrap(), Reach::Inside);
    // Before the server is named, the call waits for beforeMCPExecution, which names it.
    assert_eq!(Cursor.classify("MCP:search", &json!({}), cwd).unwrap(), Reach::Inside);
}

#[test]
fn a_payload_is_read_in_cpts_terms_and_read_once_more_unchanged() {
    let mut v = json!({
        "hook_event_name": "sessionStart", "cwd": "", "workspace_roots": ["/t/b"],
        "tool_name": "search", "mcp_server_name": "gmail", "tool_input": "{\"q\":\"x\"}",
    });
    Cursor.translate_hook(&mut v);
    assert_eq!(v["hook_event_name"], "SessionStart");
    assert_eq!(v["cwd"], "/t/b", "the workspace root stands in for an empty cwd");
    assert_eq!(v["tool_name"], "mcp__gmail__search", "an MCP tool is named by its server");
    assert_eq!(v["tool_input"], json!({"q": "x"}), "an MCP input text becomes an object");
    let once = v.clone();
    Cursor.translate_hook(&mut v);
    assert_eq!(v, once, "translating again changes nothing");

    let mut stop = json!({ "hook_event_name": "stop", "cwd": "", "workspace_roots": ["/t/b"] });
    Cursor.translate_hook(&mut stop);
    assert_eq!(stop["hook_event_name"], "Stop");
    assert_eq!(stop["cwd"], "/t/b");

    // The same translation crosses the WebAssembly wire protocol.
    let req = serde_json::to_vec(&cpt::adapter::wire::Request::TranslateHook {
        payload: json!({ "hook_event_name": "stop", "cwd": "", "workspace_roots": ["/t/b"] }),
    })
    .unwrap();
    let ans = cpt::adapter::wire::answer(&cpt::adapter::wire::serve(&Cursor, &req)).unwrap();
    assert_eq!(ans["hook_event_name"], "Stop");
    assert_eq!(ans["cwd"], "/t/b");
}

#[test]
fn a_hook_answers_in_cursors_json_and_allows_by_default() {
    let deny = Cursor.render(Some("no\nway"));
    let body: Value = serde_json::from_str(deny.stdout.as_deref().unwrap()).unwrap();
    assert_eq!(body["permission"], "deny");
    assert_eq!(body["user_message"], "no\nway");
    assert_eq!(deny.exit, 0, "the answer is the JSON; exit 0 lets Cursor read it");
    let allow: Value = serde_json::from_str(Cursor.render(None).stdout.as_deref().unwrap()).unwrap();
    assert_eq!(allow["permission"], "allow");
}

#[test]
fn an_unsigned_compartment_is_told_how_to_sign_in() {
    let why = Cursor.explain_failure("Error: Authentication required. Please run 'agent login' first").unwrap();
    assert!(why.contains("cpt run --llm cursor -- login"));
    assert!(Cursor.explain_failure("something else").is_none());
}

#[test]
fn a_cursor_agent_that_is_the_grok_cli_is_refused_and_cursors_own_build_is_not() {
    assert!(Cursor.program_version("2026.12.10-878bda3").is_ok());
    let why = Cursor.program_version("grok 2.0.15 (f5c6f2a85b5a, public 1.0.106) [unified]").unwrap_err();
    assert!(why.contains("cpt run --llm grok") && why.contains("update --channel cursor"), "{why}");
    let d = Cursor.describe();
    assert!(d.refusals.subcommands.iter().any(|s| s == "worker"), "personal and Enterprise workers are the worker command");
}

/// The payloads cursor-agent sends (as captured from its hooks), checked by cpt's hook in a
/// real tree: a file tool is judged by its path, the shell is refused, and an MCP server
/// is judged by its name, which `beforeMCPExecution` carries.
#[test]
fn its_hook_payloads_are_checked_like_any_other() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let w = |p: &str, t: &str| {
        let p = root.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    };
    w(cpt::ROOT_FILE, "");
    w("a/.label.toml", "compartment = \"a\"\n");
    w("a/secret.md", "x");
    w("b/.label.toml", "compartment = \"b\"\nallow = [\"cursor\"]\n");
    let env = cpt::hook::HookEnv { session: Some("b"), ..Default::default() };
    let b = root.join("b");
    let check = |payload: Value| cpt::hook::check(&Cursor, &payload.to_string(), &env, &b);
    let session = json!({ "conversation_id": "c1", "session_id": "c1", "cwd": "", "workspace_roots": [b] });
    let call = |tool: &str, input: Value| {
        let mut p = session.clone();
        p["hook_event_name"] = json!("preToolUse");
        p["tool_name"] = json!(tool);
        p["tool_input"] = input;
        check(p)
    };
    assert!(call("Read", json!({ "file_path": root.join("a/secret.md") })).expect("refused").contains("compartment"));
    assert!(call("Shell", json!({ "command": "ls", "cwd": "" })).expect("refused").contains("shell"));
    assert_eq!(call("Read", json!({ "file_path": root.join("b/.label.toml") })), None, "its own folder is read");
    let mcp = |server: &str| {
        let mut p = session.clone();
        p["hook_event_name"] = json!("beforeMCPExecution");
        p["tool_name"] = json!("search");
        p["tool_input"] = json!("{\"q\":\"x\"}");
        p["mcp_server_name"] = json!(server);
        check(p)
    };
    assert!(mcp("gmail").is_some(), "a connector the label does not allow is refused");
}

/// Each event cpt's hooks answer gets the fields Cursor reads for it
/// (cursor.com/docs/agent/hooks): `permission` for a tool call, `continue` and exit 2 to stop
/// at `sessionStart`, `followup_message` at `stop`, and nothing else where Cursor takes
/// nothing; a tool call's answer is left as it was.
#[test]
fn each_cursor_event_is_answered_in_the_fields_cursor_reads_for_it() {
    let body = |o: &cpt::adapter::HookOut| serde_json::from_str::<Value>(o.stdout.as_deref().unwrap()).unwrap();
    let answer = |event: &str, out: cpt::adapter::HookOut| {
        let mut o = out;
        Cursor.translate_answer(event, &mut o);
        o
    };
    // A tool call: allowed and refused as `render` says.
    for event in ["preToolUse", "beforeMCPExecution"] {
        let deny = answer(event, Cursor.render(Some("closed")));
        assert_eq!((body(&deny)["permission"].clone(), deny.exit), (json!("deny"), 0), "{event}");
        assert_eq!(body(&answer(event, Cursor.render(None)))["permission"], "allow", "{event}");
    }
    // A start that goes on says nothing; one that cpt stops is stopped by the exit code.
    assert_eq!(body(&answer("SessionStart", Cursor.render(None))), json!({}));
    let stop = cpt::adapter::HookOut {
        stdout: Some(json!({ "continue": false, "stopReason": "cpt stopped this session: x" }).to_string()),
        stderr: Some("x".into()),
        exit: 0,
    };
    let stopped = answer("SessionStart", stop);
    assert_eq!(body(&stopped), json!({ "continue": false, "user_message": "cpt stopped this session: x" }));
    assert_eq!(stopped.exit, 2, "Cursor does not stop on `continue` at sessionStart; exit 2 blocks");
    // `stop`: a message to read is a follow-up; nothing to say is an empty answer.
    let told = cpt::adapter::HookOut { stdout: Some(json!({ "decision": "block", "reason": "1 message(s) arrived" }).to_string()), stderr: None, exit: 0 };
    assert_eq!(body(&answer("Stop", told)), json!({ "followup_message": "1 message(s) arrived" }));
    assert_eq!(answer("Stop", cpt::adapter::HookOut::default()).stdout.as_deref(), Some("{}"));
    assert_eq!(body(&answer("SessionEnd", Cursor.render(None))), json!({}));
    // The same crosses the WebAssembly wire.
    let req = serde_json::to_vec(&cpt::adapter::wire::Request::TranslateAnswer { event: "SessionEnd".into(), out: Cursor.render(None) }).unwrap();
    let ans = cpt::adapter::wire::answer(&cpt::adapter::wire::serve(&Cursor, &req)).unwrap();
    assert_eq!(ans["stdout"], "{}");
}

fn tree_with_cursor() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("work");
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    std::fs::write(root.join("b/.label.toml"), "compartment = \"b\"\nallow = [\"cursor\"]\n").unwrap();
    (tmp, root)
}

/// Cursor also loads Claude Code's hooks from `.claude/settings.local.json`: one in the tree
/// stops the launch as `.claude/settings.json` does; without it, the launch is planned.
#[test]
fn a_claude_local_settings_file_in_the_tree_stops_a_cursor_launch() {
    let (_t, root) = tree_with_cursor();
    let home = root.parent().unwrap().join("home");
    let c = cpt::connect::Connections::default();
    let cwd = root.join("b");
    let input = || cpt::run::Input {
        role: None,
        cwd: &cwd,
        cpt_exe: Path::new("/bin/cpt"),
        home: &home,
        today: "2026-12-04",
        run_id: "run-1",
        connections: &c,
        llm: Some("cursor"),
        model: None,
        effort: None,
        pass_env: &[],
        agents: Path::new("/state/agents"),
        config_dir: Path::new("/config"),
    };
    assert!(cpt::run::plan(&input()).is_ok(), "nothing of Claude Code's in the tree");
    std::fs::create_dir_all(root.join("b/.claude")).unwrap();
    std::fs::write(root.join("b/.claude/settings.local.json"), r#"{"hooks": {}}"#).unwrap();
    let err = cpt::run::plan(&input()).unwrap_err();
    assert!(err.message.contains(".claude/settings.local.json") && err.message.contains("project settings"), "{err}");
}

/// cpt's hook translates a payload once: an input that is a JSON text of a JSON text is
/// checked as the text the tool gets, not as the object a second reading would make of it.
/// The same path given once as an object is allowed.
#[test]
fn a_hook_payload_is_translated_once_so_the_input_checked_is_the_one_run() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    std::fs::write(root.join("b/.label.toml"), "compartment = \"b\"\nallow = [\"cursor\"]\n").unwrap();
    let env = cpt::hook::HookEnv { session: Some("b"), ..Default::default() };
    let b = root.join("b");
    let own = json!({ "file_path": b.join(".label.toml") }).to_string();
    let run = |input: Value| {
        let p = json!({ "hook_event_name": "preToolUse", "session_id": "c1", "cwd": b, "tool_name": "Read", "tool_input": input });
        let out = cpt::hook::run(&Cursor, &p.to_string(), &env, &b);
        serde_json::from_str::<Value>(out.stdout.as_deref().unwrap()).unwrap()
    };
    assert_eq!(run(json!(own))["permission"], "allow", "a JSON text read once is the object the tool gets");
    let twice = run(json!(json!(own).to_string()));
    assert_eq!(twice["permission"], "deny", "read once, it is still a text, which names no path");
    assert!(twice["user_message"].as_str().unwrap().contains("without a path"), "{twice}");
}
