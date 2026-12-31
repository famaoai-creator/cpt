//! Adapters loaded as WebAssembly modules: they answer as the built-in ones, and cpt
//! loads only what it can trust to stay in its box.
use cpt::adapter::{self, wasm::WasmAdapter, Adapter, Launch, Rules};
use serde_json::json;
use std::path::{Path, PathBuf};

#[path = "support/tree.rs"]
mod tree;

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
        ("GetMcpTools", json!({ "server": "gmail" })),
        ("ListMcpResources", json!({})),
        ("FetchMcpResource", json!({ "server": "gmail", "uri": "x" })),
        ("FetchMcpResource", json!({ "server": "cpt", "uri": "x", "downloadPath": "work/x" })),
        ("Delete", json!({ "path": "/w/b/x" })),
        ("Execute", json!({ "code": "1" })),
        ("CreateGoal", json!({ "objective": "x" })),
        ("Await", json!({})),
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
        if name == "claude" {
            let answer = read(w.render_allow("ok").unwrap()).0.unwrap();
            assert_eq!(answer["hookSpecificOutput"]["permissionDecision"], "allow");
        }
        assert_eq!(w.render_allow("ok").map(read), b.render_allow("ok").map(read), "{name}: approval");
        assert_eq!(read(w.render(None)), read(b.render(None)), "{name}");
        for i in 0..db.usage.len() {
            assert_eq!(w.usage(i, "x/s.jsonl", &records).unwrap(), b.usage(i, "x/s.jsonl", &records).unwrap(), "{name}: usage {i}");
        }
        // What a failure means, in the agent's own words.
        for error in [
            "Not signed in. Run `grok login`.",
            "Not logged in. Please run /login",
            "401 Unauthorized",
            "Authentication required",
            "You hit your weekly limit.",
            "connection reset",
        ] {
            assert_eq!(w.explain_failure(error), b.explain_failure(error), "{name}: {error}");
            assert_eq!(w.usage_limit(error), b.usage_limit(error), "{name}: {error}");
        }
        // What it looks for on this machine, where it installs itself, and the connectors
        // its sign-in reaches, step by step.
        assert_eq!(w.detect(), b.detect(), "{name}: detection signs");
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
        for answer in [cpt::adapter::HookEventAnswer::TellBeforeStop { reason: "read them".into() }, cpt::adapter::HookEventAnswer::Quiet] {
            assert_eq!(w.render_event("Stop", &answer), b.render_event("Stop", &answer), "{name}: semantic event answer across the wire");
        }
        let stop = cpt::adapter::HookEventAnswer::StopSession { reason: "not recorded".into() };
        assert_eq!(w.render_event("SessionStart", &stop), b.render_event("SessionStart", &stop), "{name}: stop answer across the wire");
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

/// A module built before `RenderEvent` has no way to answer that request. The host then
/// uses the shared legacy event form and the module's older `TranslateAnswer` request, so
/// an already pinned adapter still says the decision in its agent's terms.
#[test]
fn a_module_before_render_event_falls_back_to_translate_answer() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cursor-wasm-legacy.wasm");
    let w = WasmAdapter::load(&p, &sha(&p)).unwrap();
    let answer = cpt::adapter::HookEventAnswer::TellBeforeStop { reason: "read them".into() };
    let out = w.render_event("Stop", &answer);
    assert_eq!(out.stdout.as_deref(), Some(r#"{"followup_message":"read them"}"#));
    assert_eq!((out.stderr.as_deref(), out.exit), (None, 0));
    // A request this module does not know is still compatibility, not a version verdict.
    assert!(w.render_allow("test").is_none());
    assert!(w.program_version("definitely not a cursor version").is_ok());
    assert!(w.detect().is_empty(), "a module before detect declares no signs");
}

/// A module whose `describe` succeeds (with `capabilities`, when given) and whose every
/// other request gets the answer `other`.
fn answering(capabilities: Option<serde_json::Value>, other: serde_json::Value) -> (tempfile::TempDir, WasmAdapter) {
    let mut describe = json!({
        "ok": {
            "name": "bad-version", "display": "Bad Version", "home_suffix": ".bad-version",
            "program": "bad-version", "program_var": "CPT_BAD_VERSION", "reserved_settings": ["hooks"],
            "refusals": { "subcommands": [], "flags": [], "ask_only": [], "project_files": [], "why": "" },
            "cwd_env": null,
        }
    });
    if let Some(calls) = capabilities {
        describe["ok"]["capabilities"] = calls;
    }
    let describe = describe.to_string();
    let other = other.to_string();
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let (describe_at, other_at) = (2048u64, 4096u64);
    let pack = |at: u64, text: &str| (at << 32) | text.len() as u64;
    // Only Describe (initial d) gets the description.
    let wat = format!(
        r#"(module
         (memory (export "memory") 1)
         (data (i32.const {describe_at}) "{}")
         (data (i32.const {other_at}) "{}")
         (func (export "cpt_abi_version") (result i32) i32.const 1)
         (func (export "cpt_alloc") (param i32) (result i32) i32.const 1024)
         (func (export "cpt_call") (param i32 i32) (result i64)
           (if (result i64)
             (i32.ne (i32.load8_u offset=9 (local.get 0)) (i32.const 100))
             (then (i64.const {other_answer}))
             (else (i64.const {describe_answer})))))"#,
        escape(&describe),
        escape(&other),
        describe_at = describe_at,
        other_at = other_at,
        describe_answer = pack(describe_at, &describe),
        other_answer = pack(other_at, &other),
    );
    let t = tempfile::tempdir().unwrap();
    let (p, h) = module(t.path(), "bad-version.wasm", &wat);
    let w = WasmAdapter::load(&p, &h).unwrap();
    (t, w)
}

#[test]
fn a_module_that_knows_program_version_but_fails_is_not_accepted_as_legacy() {
    for (capabilities, message, refuse) in [
        (None, "bad request inside the adapter", true),
        (Some(json!(["program_version", "render_allow"])), "bad request: unknown variant `program_version`", true),
        (Some(json!([])), "this request must not be sent", false),
    ] {
        let (_t, w) = answering(capabilities, json!({ "err": message }));
        assert_eq!(w.render_allow("approval").map(|out| out.exit), refuse.then_some(2));
        let result = w.program_version("any version");
        if refuse {
            assert!(result.unwrap_err().contains(message));
        } else {
            result.unwrap();
        }
    }
}

/// What a module reports in `capabilities` is the one decision on what it is asked. The
/// words of an error decide nothing for it: a request it has and fails is a failure, said
/// to `cpt ext check`, never "the module does not have it".
#[test]
fn the_capability_list_decides_and_a_failure_is_not_nothing_to_say() {
    let denied = || cpt::adapter::HookOut { stdout: Some("{}".into()), stderr: None, exit: 2 };
    // It lists explain_failure and fails it (as a module out of fuel does).
    let (_t, w) = answering(Some(json!(["explain_failure"])), json!({ "err": "out of fuel" }));
    assert_eq!(w.explain_failure("x"), None, "cpt goes on without an explanation");
    let failing = w.failing_optional_requests();
    assert!(failing.iter().any(|f| f.starts_with("explain_failure: ") && f.contains("out of fuel")), "{failing:?}");
    // Not listed, and not on the wire before the list: never asked, so nothing to report of them.
    assert!(!failing.iter().any(|f| f.starts_with("usage_limit") || f.starts_with("render_allow")), "{failing:?}");
    assert_eq!(w.usage_limit("x"), None);
    assert!(w.optional_requests().contains(&"explain_failure") && !w.optional_requests().contains(&"usage_limit"));

    // A module that reports capabilities has translate_answer (it was on the wire before
    // the list): the words "unknown variant" do not make its failure a compatibility case.
    let (_t, w) = answering(Some(json!([])), json!({ "err": "bad request: unknown variant `translate_answer`" }));
    let mut out = denied();
    w.translate_answer("PreToolUse", &mut out);
    assert!(out.exit == 2 && out.stderr.as_deref().is_some_and(|e| e.contains("refusing")), "{out:?}");

    // A module without capabilities (built before 2026-12-16) is asked, and answers for
    // itself: by kind, or in the words its own JSON reader had then.
    for unknown in [
        json!({ "err": "this adapter has no such request", "kind": "unknown_request" }),
        json!({ "err": "bad request: unknown variant `translate_answer`, expected one of `describe`" }),
    ] {
        let (_t, w) = answering(None, unknown);
        let mut out = denied();
        w.translate_answer("PreToolUse", &mut out);
        assert_eq!(out, denied(), "the answer stays as cpt wrote it");
        assert!(w.failing_optional_requests().iter().all(|f| !f.starts_with("translate_answer")));
    }
    let (_t, w) = answering(None, json!({ "err": "trapped" }));
    let mut out = denied();
    w.translate_answer("PreToolUse", &mut out);
    assert!(out.stderr.as_deref().is_some_and(|e| e.contains("refusing")), "{out:?}");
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

#[test]
fn a_guest_response_must_fit_before_decoding() {
    let dir = tempfile::tempdir().unwrap();
    for (result, why) in [(u32::MAX as u64, "exceeds the memory limit"), ((65535u64 << 32) | 2, "outside guest memory")] {
        let wat = format!(
            r#"(module (memory (export "memory") 1)
            (func (export "cpt_abi_version") (result i32) i32.const 1)
            (func (export "cpt_alloc") (param i32) (result i32) i32.const 0)
            (func (export "cpt_call") (param i32 i32) (result i64) i64.const {result}))"#
        );
        let (path, hash) = module(dir.path(), "bounds.wasm", &wat);
        let err = WasmAdapter::load(&path, &hash).unwrap_err();
        assert!(err.contains(why), "{err}");
    }
}

#[test]
fn the_catalog_and_the_wire_use_the_loaders_versions() {
    let points = cpt::ext::points();
    for (kind, abi) in [("adapter", cpt_adapter::wire::ABI_VERSION), ("driver", cpt_adapter::driver::DRIVER_ABI_VERSION)] {
        let p = points.iter().find(|p| p["kind"] == kind).unwrap();
        assert_eq!(p["abi_version"], abi);
        assert!(p["contract"].as_str().unwrap().contains(&format!("ABI {abi} ")));
        assert_eq!(p["memory_bytes"], cpt::adapter::wasm::MEMORY_BYTES);
        assert!(include_str!("../docs/extending.md").contains(&format!("{kind} は ABI {abi}")));
    }
    let builtin = adapter::for_agent(cpt::connect::Agent::Builtin("devin")).unwrap();
    let response = cpt_adapter::wire::serve(builtin, br#"{"call":"describe"}"#);
    let value = cpt_adapter::wire::answer(&response).unwrap();
    assert_eq!(value["capabilities"], json!(cpt_adapter::wire::CAPABILITIES));
    assert_eq!(points.iter().find(|p| p["kind"] == "adapter").unwrap()["capabilities"], json!(cpt_adapter::wire::CAPABILITIES));
}

/// The handbook says what the code has: the capability names, how many adapters are built
/// in, and where the trait is.
#[test]
fn the_handbook_names_the_capabilities_and_the_built_in_adapters_as_the_code_has_them() {
    let doc = include_str!("../docs/extending.md");
    let section = |key: &str| doc.split_once(&format!("<!-- {key} -->")).unwrap().1.split_once(&format!("<!-- /{key} -->")).unwrap().0;
    let named: Vec<&str> = section("capabilities").split('`').skip(1).step_by(2).collect();
    assert_eq!(named, cpt_adapter::wire::CAPABILITIES, "docs/extending.md lists the capabilities in the wire's order");
    assert!(doc.contains(&format!("組み込みの{}つ（", adapter::all().len())), "docs/extending.md says how many adapters are built in");
    for a in adapter::all() {
        assert!(doc.contains(&a.describe().display), "docs/extending.md does not name {}", a.describe().display);
    }
    assert!(doc.contains("`crates/cpt-adapter` の `Adapter` trait") && !doc.contains("`src/adapter/` の `Adapter` trait"));
}

#[test]
fn aliases_share_a_pin_but_distinct_modules_cannot_claim_either_identity() {
    let t = tree::Tree::new();
    t.label("acme", "acme", "allow=['first','second']");
    let config = t.config.as_path();
    let guest = |id: &str, name: &str, suffix: &str| {
        let mut d = adapter::by_name("devin").unwrap().describe();
        d.name = name.into();
        d.home_suffix = suffix.into();
        let answer = json!({"ok":d}).to_string();
        let wat = format!(
            r#"(module (memory (export "memory") 1)
          (data (i32.const 1024) "{}")
          (func (export "cpt_abi_version") (result i32) i32.const 1)
          (func (export "cpt_alloc") (param i32) (result i32) i32.const 0)
          (func (export "cpt_call") (param i32 i32) (result i64) i64.const {}))"#,
            answer.replace('\\', "\\\\").replace('"', "\\\""),
            (1024u64 << 32) | answer.len() as u64
        );
        let (_, pin) = module(config, &format!("{id}.wasm"), &wat);
        format!("[{id}]\nkind='llm'\nadapter='{id}.wasm'\nadapter_sha256='{pin}'\n")
    };
    let a = guest("first", "demo", ".demo");
    let alias = guest("second", "demo", ".demo");
    let other = guest("other", "independent", ".independent");
    let file = config.join("connections.toml");
    std::fs::write(&file, format!("{a}{alias}{other}")).unwrap();
    let inv = adapter::inventory(Some(config));
    assert!(inv.errors.is_empty(), "{:?}", inv.errors);
    assert_eq!(inv.adapters.len(), adapter::all().len() + 2);
    // A different file with the same declared pin must still be checked.
    let alias_file = config.join("second.wasm");
    let original = std::fs::read(&alias_file).unwrap();
    std::fs::write(&alias_file, b"wrong bytes").unwrap();
    let errors = cpt::ext::check(config).unwrap().0;
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("second"));
    assert!(adapter::of_llm(config, "first").is_ok());
    assert!(adapter::of_llm(config, "second").is_err());
    std::fs::write(alias_file, original).unwrap();
    for b in [guest("third", "demo", ".separate"), guest("fourth", "separate", ".demo")] {
        std::fs::write(&file, format!("{a}{alias}{b}{other}")).unwrap();
        let inv = adapter::inventory(Some(config));
        assert_eq!(inv.errors.len(), 3, "{:?}", inv.errors);
        let (field, peer) = if b.starts_with("[third]") { ("name", "third") } else { ("home_suffix", "fourth") };
        assert!(inv.errors.iter().any(|e| e.contains("first") && e.contains(field) && e.contains(peer) && e.contains("connections.toml")), "{:?}", inv.errors);
        assert_eq!(inv.adapters.len(), adapter::all().len() + 1);
        assert_eq!(cpt::ext::check(config).unwrap().0.len(), 3);
        cpt::ext::accept(Some(&t.root), config, &t.state, "test").unwrap();
        for args in [&["hook", "llm", "first"][..], &["run", "--print", "--llm", "first"], &["ask", "--llm", "first", "test"]] {
            let result = t.cpt("acme").args(args).output().unwrap();
            let report = format!("{}{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
            assert!(!result.status.success() && report.contains("shared by different modules"), "{args:?}: {report}");
        }
        let c = cpt::connect::Connections::load(config).unwrap();
        for name in c.names() {
            assert_eq!(adapter::resolve(&c.kind(&name).unwrap(), config).is_ok(), name == "other");
            assert_eq!(adapter::of_llm(config, &name).is_ok(), name == "other");
        }
    }
}

#[test]
fn hook_deadline_covers_module_loading() {
    let t = tree::Tree::new();
    let (_, pin) = module(
        &t.config,
        "slow.wasm",
        r#"(module
      (memory (export "memory") 1)
      (func (export "cpt_abi_version") (result i32) i32.const 1)
      (func (export "cpt_alloc") (param i32) (result i32) i32.const 0)
      (func (export "cpt_call") (param i32 i32) (result i64) (loop br 0) unreachable))"#,
    );
    std::fs::write(t.config.join("connections.toml"), format!("[slow]\nkind='llm'\nadapter='slow.wasm'\nadapter_sha256='{pin}'\n")).unwrap();
    let out = t.cpt("").env("CPT_HOOK_DEADLINE_MS", "25").args(["hook", "llm", "slow"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("did not finish in time"), "{out:?}");
    let answer: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(answer["hookSpecificOutput"]["permissionDecision"], "deny");
}

/// `cpt ext check` says what a loaded adapter publishes that cpt asks of built-in adapters
/// only (worth knowing), and which of its optional requests fail (wrong).
#[test]
fn ext_check_says_what_a_loaded_adapter_is_not_asked_and_what_it_fails() {
    let t = tree::Tree::new();
    let claude_fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-wasm.wasm");
    let bytes = std::fs::read(claude_fixture).unwrap();
    std::fs::create_dir_all(t.config.join("adapters")).unwrap();
    std::fs::write(t.config.join("adapters/claude.wasm"), &bytes).unwrap();
    let pin = cpt::audit::sha256_hex(&bytes);
    tree::write(&t.config, "connections.toml", &format!("[claude-w]\nkind = \"llm\"\nadapter = \"adapters/claude.wasm\"\nadapter_sha256 = \"{pin}\"\n"));
    let (wrong, _) = cpt::ext::check(&t.config).unwrap();
    assert!(wrong.is_empty(), "{wrong:?}");
    let notes = cpt::ext::adapter_notes(&t.config).unwrap();
    assert!(notes.iter().any(|n| n.starts_with("adapter 'claude-w': ") && n.contains("built-in adapter")), "{notes:?}");
    // What the notes are made from, for an adapter with prices and a sign-in's connectors.
    let claude = adapter::by_name("claude").unwrap();
    let said = adapter::only_of_builtins(claude);
    assert!(said.iter().any(|n| n.contains("prices.json")) && said.iter().any(|n| n.contains("claude-ai")), "{said:?}");

    // A module that lists a request and fails it: wrong, with the request's name.
    let (_dir, failing) = answering(Some(json!(["explain_failure"])), json!({ "err": "out of fuel" }));
    drop(failing);
    let module = std::fs::read(_dir.path().join("bad-version.wasm")).unwrap();
    std::fs::write(t.config.join("adapters/bad.wasm"), &module).unwrap();
    let pin = cpt::audit::sha256_hex(&module);
    tree::write(&t.config, "connections.toml", &format!("[bad]\nkind = \"llm\"\nadapter = \"adapters/bad.wasm\"\nadapter_sha256 = \"{pin}\"\n"));
    let (wrong, _) = cpt::ext::check(&t.config).unwrap();
    assert!(wrong.iter().any(|w| w.contains("bad: its request explain_failure: ") && w.contains("out of fuel")), "{wrong:?}");
    let out = t.cpt("").args(["ext", "check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(report["wrong"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("explain_failure")), "{report}");
}
