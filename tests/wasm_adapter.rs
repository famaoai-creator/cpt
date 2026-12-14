//! Adapters loaded as WebAssembly modules: they answer as the built-in ones, and cpt
//! loads only what it can trust to stay in its box.
use cpt::adapter::{self, wasm::WasmAdapter, Adapter, Launch, Rules};
use serde_json::json;
use std::path::{Path, PathBuf};

/// The built-in Devin adapter compiled to WebAssembly (adapters/builtin-wasm --features devin), renamed.
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/devin-wasm.wasm")
}

fn sha(p: &Path) -> String {
    cpt::audit::sha256_hex(&std::fs::read(p).unwrap())
}

fn module(dir: &Path, name: &str, wat: &str) -> (PathBuf, String) {
    let p = dir.join(name);
    std::fs::write(&p, wat::parse_str(wat).unwrap()).unwrap();
    let h = sha(&p);
    (p, h)
}

fn rules() -> Rules {
    Rules {
        compartment: "company-b".into(),
        run: "run-1".into(),
        root: "/w".into(),
        dir: "/w/b".into(),
        agent_home: "/state/agents/company-b.devin-wasm".into(),
        hook_command: "'/bin/cpt' hook llm devin-wasm".into(),
        hidden: vec!["/w/a".into(), "/home/.claude".into()],
        read_only: vec!["/w/b/inbox".into()],
        hosts: vec!["github.com".into()],
        servers: serde_json::from_value(json!({ "cpt": { "command": "/bin/cpt", "args": ["mcp"] } })).unwrap(),
        run_dir: "/state/run".into(),
        ..Rules::default()
    }
}

#[test]
fn a_loaded_adapter_answers_as_the_built_in_one() {
    let w = WasmAdapter::load(&fixture(), &sha(&fixture())).unwrap();
    let builtin = adapter::for_agent(cpt::connect::Agent::Builtin("devin")).unwrap();
    let d = w.describe();
    assert_eq!((d.name.as_str(), d.home_suffix.as_str()), ("devin-wasm", ".devin-wasm"));
    adapter::check_describe(&d, false).unwrap();
    assert_eq!(d.refusals, builtin.describe().refusals);

    let r = rules();
    let (a, b): (Launch, Launch) = (w.launch(&r).unwrap(), builtin.launch(&r).unwrap());
    assert_eq!(json!(a), json!(b), "the same launch, through the wire");
    adapter::check_launch(&a, &r).unwrap();

    let cwd = Path::new("/w/b");
    for (tool, input) in [
        ("read", json!({ "file_path": "/w/a/x" })),
        ("write", json!({ "path": "work/x" })),
        ("glob", json!({ "pattern": "../a/**" })),
        ("exec", json!({ "command": "ls" })),
        ("webfetch", json!({ "url": "https://example.com" })),
        ("request_scope", json!({})),
        ("mcp_call_tool", json!({ "server": "gmail" })),
        ("apply_patch", json!({ "input": "*** Add File: ../a/z\n" })),
        ("nobody_knows", json!({})),
    ] {
        assert_eq!(w.classify(tool, &input, cwd).unwrap(), builtin.classify(tool, &input, cwd).unwrap(), "{tool}");
    }
    assert!(w.classify("write", &json!({}), cwd).is_err(), "an error comes back as one");
    assert_eq!(w.render(Some("closed")), builtin.render(Some("closed")));
    assert_eq!(w.render(None), builtin.render(None));
}

#[test]
fn only_the_pinned_bytes_load() {
    let e = WasmAdapter::load(&fixture(), &"0".repeat(64)).unwrap_err();
    assert!(e.contains("sha256"), "{e}");
}

#[test]
fn a_module_that_imports_anything_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, h) = module(
        t.path(),
        "imports.wasm",
        r#"(module (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32))) (memory (export "memory") 1))"#,
    );
    let e = WasmAdapter::load(&p, &h).unwrap_err();
    assert!(e.contains("imports"), "{e}");
}

#[test]
fn another_abi_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, h) = module(t.path(), "abi.wasm", r#"(module (memory (export "memory") 1) (func (export "cpt_abi_version") (result i32) i32.const 99))"#);
    let e = WasmAdapter::load(&p, &h).unwrap_err();
    assert!(e.contains("ABI 99"), "{e}");
}

#[test]
fn a_module_that_never_answers_runs_out_of_fuel() {
    let t = tempfile::tempdir().unwrap();
    let (p, h) = module(
        t.path(),
        "loop.wasm",
        r#"(module (memory (export "memory") 1)
             (func (export "cpt_abi_version") (result i32) i32.const 1)
             (func (export "cpt_alloc") (param i32) (result i32) i32.const 16)
             (func (export "cpt_call") (param i32 i32) (result i64) (loop $l (br $l)) i64.const 0))"#,
    );
    let started = std::time::Instant::now();
    let e = WasmAdapter::load(&p, &h).unwrap_err();
    assert!(e.contains("cpt_call"), "{e}");
    assert!(started.elapsed().as_secs() < 30, "the budget ends it");
}

#[test]
fn cpt_checks_what_any_adapter_returns() {
    let r = rules();
    let outside = Launch { files: vec![("/home/me/.bashrc".into(), "x".into())], ..Launch::default() };
    assert!(adapter::check_launch(&outside, &r).unwrap_err().message.contains(".bashrc"));
    let climbing = Launch { files: vec![("/state/agents/company-b.devin-wasm/../company-a.devin/x".into(), "x".into())], ..Launch::default() };
    assert!(adapter::check_launch(&climbing, &r).is_err());
    let session = Launch { env: vec![("CPT_SESSION".into(), "company-a".into())], ..Launch::default() };
    assert!(adapter::check_launch(&session, &r).unwrap_err().message.contains("CPT_SESSION"));
    let fine = Launch {
        files: vec![("/state/agents/company-b.devin-wasm/config/x.json".into(), "{}".into())],
        env: vec![("HOME".into(), "/state/agents/company-b.devin-wasm".into())],
        ..Launch::default()
    };
    adapter::check_launch(&fine, &r).unwrap();
}

#[test]
fn a_connection_pins_its_adapter() {
    let parse = cpt::connect::Connections::parse;
    let h = "a".repeat(64);
    let ok = parse(&format!("[g]\nkind = \"llm\"\nadapter = \"adapters/g.wasm\"\nadapter_sha256 = \"{h}\"\n")).unwrap();
    assert!(matches!(ok.kind("g"), Some(cpt::connect::Kind::Llm { agent: cpt::connect::Agent::Wasm, wasm: Some(_), .. })));
    assert!(parse("[g]\nkind = \"llm\"\nadapter = \"adapters/g.wasm\"\n").unwrap_err().message.contains("both"));
    assert!(parse(&format!("[g]\nkind = \"llm\"\nadapter = \"/tmp/g.wasm\"\nadapter_sha256 = \"{h}\"\n")).is_err());
    assert!(parse(&format!("[g]\nkind = \"llm\"\nadapter = \"../g.wasm\"\nadapter_sha256 = \"{h}\"\n")).is_err());
    assert!(parse(&format!("[g]\nkind = \"llm\"\nagent = \"codex\"\nadapter = \"g.wasm\"\nadapter_sha256 = \"{h}\"\n")).is_err());
    assert!(parse("[g]\nkind = \"llm\"\nadapter = \"g.wasm\"\nadapter_sha256 = \"xyz\"\n").is_err());
}

/// Every built-in adapter, compiled to WebAssembly (adapters/builtin-wasm, one feature
/// each), answers as the built-in one: description (but its name and folder), launch,
/// `cpt ask`, every tool any agent has, refusals, and what its sessions used.
#[test]
fn every_built_in_adapter_answers_the_same_as_webassembly() {
    use cpt::connect::Agent;
    let tools: Vec<(&str, serde_json::Value)> = vec![
        ("Read", json!({ "file_path": "/w/a/x" })),
        ("Write", json!({ "file_path": "work/x" })),
        ("Bash", json!({ "command": "ls" })),
        ("Glob", json!({ "pattern": "../a/**" })),
        ("WebFetch", json!({ "url": "https://example.com" })),
        ("mcp__gmail__send", json!({})),
        ("mcp__cpt__read", json!({})),
        ("apply_patch", json!({ "input": "*** Add File: ../a/z\n" })),
        ("read", json!({ "file_path": "/w/a/x" })),
        ("exec", json!({ "command": "ls" })),
        ("read_file", json!({ "target_file": "/w/a/x", "Path": "/w/a/x" })),
        ("write", json!({ "file_path": "work/x" })),
        ("run_terminal_command", json!({ "command": "ls" })),
        ("use_tool", json!({ "tool_name": "gmail__send" })),
        ("view_file", json!({ "AbsolutePath": "/w/a/x" })),
        ("write_to_file", json!({ "TargetFile": "/w/b/x" })),
        ("run_command", json!({ "CommandLine": "ls" })),
        ("mcp_tool", json!({ "ServerName": "gmail" })),
        ("invoke_subagent", json!({})),
        ("nobody_knows", json!({})),
    ];
    let records = [
        r#"{"type":"assistant","sessionId":"s","requestId":"r","timestamp":"2026-12-05T10:00:00Z","message":{"id":"m","model":"claude-opus-5-5","usage":{"input_tokens":3,"output_tokens":5,"cache_read_input_tokens":7}}}"#.to_owned(),
        r#"{"sessionId":"s","turns":[{"turnNumber":1,"endedAt":"2026-12-05T10:00:00Z","modelUsage":{"grok-4.7":{"inputTokens":10,"outputTokens":2,"cachedReadTokens":4}}}]}"#.to_owned(),
    ];
    for (name, agent) in [
        ("claude", Agent::Builtin("claude")),
        ("codex", Agent::Builtin("codex")),
        ("devin", Agent::Builtin("devin")),
        ("grok", Agent::Builtin("grok")),
        ("cursor", Agent::Builtin("cursor")),
        ("agy", Agent::Builtin("agy")),
        ("api", Agent::Builtin("api")),
    ] {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}-wasm.wasm"));
        let w = WasmAdapter::load(&p, &sha(&p)).unwrap();
        let b = adapter::for_agent(agent).unwrap();
        let (dw, db) = (w.describe(), b.describe());
        assert_eq!((dw.name.as_str(), dw.home_suffix.clone()), (format!("{name}-wasm").as_str(), format!(".{name}-wasm")));
        assert_eq!(cpt::adapter::Describe { name: db.name.clone(), home_suffix: db.home_suffix.clone(), ..dw.clone() }, db, "{name}");
        adapter::check_describe(&dw, false).unwrap();
        let mut r = rules();
        r.agent_home = format!("/state/agents/company-b.{name}-wasm");
        r.hook_command = format!("'/bin/cpt' hook llm {name}-wasm");
        r.model = Some("m1".into());
        r.no_shell = true;
        r.no_subagents = true;
        r.llm_settings.insert("protocol".into(), json!("anthropic"));
        let (a, bl) = (w.launch(&r), b.launch(&r));
        assert_eq!(json!(a.as_ref().ok()), json!(bl.as_ref().ok()), "{name}: launch");
        assert_eq!(a.err(), bl.err(), "{name}: launch error");
        assert_eq!(w.ask(Some("c1")), b.ask(Some("c1")), "{name}: ask");
        let cwd = Path::new("/w/b");
        for (tool, input) in &tools {
            assert_eq!(w.classify(tool, input, cwd), b.classify(tool, input, cwd), "{name}: {tool}");
        }
        // The hook's answer as the agent reads it: JSON compared as JSON (a module's serde_json
        // may keep another key order).
        let read = |h: cpt::adapter::HookOut| {
            let out = h.stdout.as_deref().map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap_or_else(|_| json!(s)));
            (out, h.stderr, h.exit)
        };
        assert_eq!(read(w.render(Some("closed"))), read(b.render(Some("closed"))), "{name}");
        assert_eq!(read(w.render(None)), read(b.render(None)), "{name}");
        for i in 0..db.usage.len() {
            assert_eq!(w.usage(i, "x/s.jsonl", &records).unwrap(), b.usage(i, "x/s.jsonl", &records).unwrap(), "{name}: usage {i}");
        }
        // Where it installs itself, and the connectors its sign-in reaches, step by step.
        assert_eq!(w.install_paths(), b.install_paths(), "{name}: install paths");
        assert_eq!(w.hosted(), b.hosted(), "{name}: hosted");
        assert_eq!(w.hosted_allow("Google Drive"), b.hosted_allow("Google Drive"), "{name}: hosted allow");
        let listed = json!({ "stdout": "claude.ai Gmail: https://g - ✓ Connected\n", "stderr": "", "code": 0 });
        for (op, so_far) in [
            (cpt::hosted::Op::List, vec![]),
            (cpt::hosted::Op::Find { connector: "Gmail".into(), tool: "search_threads".into() }, vec![listed.clone()]),
            (cpt::hosted::Op::Find { connector: "Gmail".into(), tool: "send".into() }, vec![listed]),
        ] {
            assert_eq!(json!(w.hosted_step(&op, &so_far, "/r").ok()), json!(b.hosted_step(&op, &so_far, "/r").ok()), "{name}: {op:?}");
        }
        let claude_json = r#"{"mcpServers":{"x":{"command":"x"}}}"#;
        assert_eq!(
            w.hosted_guard(".claude.json", "/h/.claude.json", "/h", claude_json),
            b.hosted_guard(".claude.json", "/h/.claude.json", "/h", claude_json),
            "{name}: guard"
        );
        // The host prefixes a module's error with its path, so compare the decision.
        // A module built before ProgramVersion answers "bad request", which the host accepts;
        // agents that accept every line still match. Grok and Cursor do not.
        for line in ["grok 2.0.15 (abc, public 1.0.106) [unified]", "2026.12.10-878bda3"] {
            assert_eq!(w.program_version(line).is_ok(), b.program_version(line).is_ok(), "{name}: version {line}");
        }
    }
}

/// A hook's answer to an event other than a tool call is said in the agent's terms by a
/// module as by the built-in adapter (Cursor's `followup_message` at `stop`, Antigravity's
/// `continue`, and its payload read as Claude Code's); an agent with
/// nothing to change keeps cpt's answer as it was.
#[test]
fn a_module_says_an_events_answer_in_its_agents_terms_like_the_built_in_one() {
    let told = adapter::HookOut { stdout: Some(json!({ "decision": "block", "reason": "read them" }).to_string()), stderr: None, exit: 0 };
    for name in ["cursor", "claude", "agy"] {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}-wasm.wasm"));
        let w = WasmAdapter::load(&p, &sha(&p)).unwrap();
        let b = adapter::by_name(name).unwrap();
        let (mut ow, mut ob) = (told.clone(), told.clone());
        w.translate_answer("Stop", &mut ow);
        b.translate_answer("Stop", &mut ob);
        assert_eq!(ow, ob, "{name}");
        if name == "cursor" {
            assert_eq!(ow.stdout.as_deref(), Some(r#"{"followup_message":"read them"}"#));
        } else if name == "agy" {
            assert_eq!(ow.stdout.as_deref(), Some(r#"{"decision":"continue","reason":"read them"}"#));
            // Its payload is read as Claude Code's by the module as by the built-in adapter.
            let payload =
                json!({ "hookEventName": "PreToolUse", "conversationId": "c", "toolCall": { "name": "view_file", "args": { "AbsolutePath": "/w/a" } } });
            let (mut pw, mut pb) = (payload.clone(), payload);
            w.translate_hook(&mut pw);
            b.translate_hook(&mut pb);
            assert_eq!(pw, pb);
            assert_eq!(
                (pw["hook_event_name"].as_str(), pw["session_id"].as_str(), pw["tool_name"].as_str()),
                (Some("PreToolUse"), Some("c"), Some("view_file"))
            );
            assert_eq!(pw["tool_input"], json!({ "AbsolutePath": "/w/a" }));
        } else {
            assert_eq!(ow, told, "Claude Code reads cpt's answer as it is");
        }
    }
}

/// A launch run by a WebAssembly build of the Claude adapter checks the agent's folder with
/// that module's guard, like the built-in one: MCP servers of its own (which Claude Code
/// would start outside every sandbox without --strict-mcp-config) stop it.
#[test]
fn a_webassembly_claude_adapter_refuses_a_folder_with_its_own_mcp_servers() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-wasm.wasm");
    let w = WasmAdapter::load(&p, &sha(&p)).unwrap();
    let home = tempfile::tempdir().unwrap();
    cpt::run::own_mcp_servers(&w, home.path()).unwrap();
    std::fs::write(home.path().join(".claude.json"), r#"{"mcpServers":{"x":{"command":"x"}}}"#).unwrap();
    assert!(cpt::run::own_mcp_servers(&w, home.path()).is_err());
}
