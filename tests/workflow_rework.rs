//! Exercise Workflow routing, role reuse, and quality-ranked suggestion end to end
//! with the real CPT store and a deterministic localhost OpenAI-compatible mock server.
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use cpt::work::{self, Criterion, Verdict};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use tree::Tree;

/// Minimal localhost OpenAI chat-completions stand-in:
/// - First turn (no `role: "tool"` message yet): emits a single `Write` tool call.
/// - Follow-up turn (after `Write` executed): replies `"done"`.
///
/// Always reports non-zero `prompt_tokens` so `cpt context` records peak input tokens.
fn serve_openai() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut len = 0usize;
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                let trimmed = line.trim_end();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        len = v.trim().parse().unwrap();
                    }
                }
            }
            let mut raw = vec![0u8; len];
            reader.read_exact(&mut raw).unwrap();
            let body: Value = serde_json::from_slice(&raw).unwrap();
            let messages = body["messages"].as_array().unwrap();
            let had_tool_result = messages.iter().any(|m| m["role"] == "tool");
            let message = if had_tool_result {
                json!({ "role": "assistant", "content": "done" })
            } else {
                let all_text = messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
                let (path, content) = if all_text.contains("work/summary.md") {
                    ("work/summary.md", "Approved total: 82 entries")
                } else {
                    ("work/report.md", "Verified sample: 37 responses")
                };
                let args = json!({ "file_path": path, "content": content }).to_string();
                json!({
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "c1",
                        "type": "function",
                        "function": { "name": "Write", "arguments": args }
                    }]
                })
            };
            let finish = if had_tool_result { "stop" } else { "tool_calls" };
            let out = json!({
                "id": "chat-mock",
                "model": body["model"],
                "choices": [{ "index": 0, "message": message, "finish_reason": finish }],
                "usage": { "prompt_tokens": 120, "completion_tokens": 10 }
            })
            .to_string();
            let mut writer = stream;
            write!(writer, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len()).unwrap();
        }
    });
    port
}

fn setup(port: u16) -> (Tree, work::Place) {
    let t = Tree::new();
    t.label(
        "demo",
        "demo",
        r#"allow = ["codex","local"]
[role.writer]
llms = ["codex"]
write = ["work"]
shell = false
connections = []
[role.editor]
llms = ["local"]
write = ["work"]
shell = false
connections = []
"#,
    );
    tree::write(
        &t.config,
        "connections.toml",
        &format!(
            r#"[local]
kind = "llm"
agent = "api"
model = "mock-model"
settings = {{ protocol = "openai", file_tools_only = true, url = "http://127.0.0.1:{port}/v1", body = {{ temperature = 0, max_tokens = 512 }} }}
"#
        ),
    );
    tree::write(&t.config, "ext/workflow.toml", "cpt.scopes = [\"demo\"]\n");
    let p = work::Place { root: t.root.clone(), dir: t.root.join("demo"), compartment: cpt::CompartmentId::new("demo").unwrap() };
    t.write("demo/work/report.md", "Draft: 37");
    work::open(
        &p,
        "Use the Write tool to replace work/report.md with the reviewer feedback verbatim.",
        vec![Criterion::Artifact("work/report.md".into())],
        "person:test",
    )
    .unwrap();
    (t, p)
}

fn workflow(t: &Tree, action: &str, alternate: &str, success: bool) -> Value {
    invoke(t, &[action, "w1", "writer", "--rework-role", alternate], success)
}

fn invoke(t: &Tree, args: &[&str], success: bool) -> Value {
    let mut cmd = std::process::Command::new(tree::package_exe("cpt-workflow"));
    tree::without_cpt_env(&mut cmd);
    let dir = t.root.join("demo");
    let out = cmd
        .current_dir(&dir)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .arg(env!("CARGO_BIN_EXE_cpt"))
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{}", String::from_utf8_lossy(&out.stderr));
    if success {
        let value = serde_json::from_slice(&out.stdout).unwrap();
        if args.first() == Some(&"suggest-role") {
            schema::validate(std::path::Path::new("projects/workflow/schemas/cpt.workflow-role-suggestion-1.schema.json"), &value);
        }
        value
    } else {
        Value::Null
    }
}

fn review(p: &work::Place) {
    work::evidence(p, "w1", 0, "draft", "writer").unwrap();
    work::deliver(p, "w1", "draft", "writer").unwrap();
    work::verdict(p, "w1", Verdict::Rework, "Verified sample: 37 responses", "person:test").unwrap();
}

#[test]
fn workflow_routes_only_the_new_revision_and_preserves_the_selected_plan() {
    let (t, p) = setup(1);
    let empty = invoke(&t, &["suggest-role", "w1"], true);
    assert_eq!(empty["reason"], "no_match");
    assert!(empty["explanation"]["ja"].as_str().unwrap().contains("受け入れ実績"));
    assert!(empty["explanation"]["en"].as_str().unwrap().contains("No accepted work"));
    invoke(&t, &["suggest-role", "w1", "--semantic", "ja"], false);
    invoke(&t, &["suggest-role", "w1", "--unknown"], false);
    assert_eq!(empty["examined"], 0);
    assert!(empty.get("quality").is_none());
    assert_eq!(invoke(&t, &["suggest-role", "w1", "--quality"], true)["quality"], json!([]));
    let draft = workflow(&t, "plan", "editor", true);
    assert_eq!(draft["plan"]["role"], "writer");
    assert_eq!(draft["revision"], 0);
    review(&p);
    workflow(&t, "plan", "missing", false);
    let revised = workflow(&t, "plan", "editor", true);
    assert_eq!(revised["plan"]["role"], "editor");
    assert_eq!(revised["revision"], 1);
    assert_ne!(revised["attempt"]["ref"], draft["attempt"]["ref"]);
    assert_eq!(workflow(&t, "plan", "editor", true)["attempt"]["ref"], revised["attempt"]["ref"]);
    assert_eq!(work::load(&t.root, &p.compartment).unwrap()["w1"].status, work::Status::Open);
}

#[test]
fn rework_role_acceptance_quality_and_role_reuse_end_to_end() {
    let port = serve_openai();
    let (t, p) = setup(port);
    review(&p);
    let plan = workflow(&t, "plan", "editor", true);
    assert_eq!(plan["plan"]["role"], "editor");
    let revised = workflow(&t, "run", "editor", true);
    assert_eq!(revised["status"], "delivered");
    assert_eq!(revised["attempt"]["ref"], plan["attempt"]["ref"]);
    assert_eq!(std::fs::read_to_string(p.dir.join("work/report.md")).unwrap(), "Verified sample: 37 responses");
    assert!(revised["attempt"]["ask_ms"].is_number());

    work::open(
        &p,
        "Use the Write tool to replace work/summary.md with the exact text between brackets (exclude brackets): [Approved total: 82 entries]",
        vec![Criterion::Artifact("work/summary.md".into())],
        "person:test",
    )
    .unwrap();
    let reuse = ["plan", "w2", "--role-from", "w1"];
    invoke(&t, &reuse, false);
    let suggest = ["suggest-role", "w2"];
    assert!(invoke(&t, &suggest, true)["suggestion"].is_null());

    let accepted = work::verdict(&p, "w1", Verdict::Accept, "", "person:test").unwrap();
    let original = cpt_client::files::read_file_at_most(&accepted[0], 128).unwrap();
    std::fs::write(&accepted[0], "Changed after acceptance").unwrap();
    invoke(&t, &reuse, false);
    assert!(invoke(&t, &suggest, true)["suggestion"].is_null());
    std::fs::write(&accepted[0], original).unwrap();

    let advice = invoke(&t, &["suggest-role", "w2", "--quality"], true);
    assert_eq!(advice["quality"][0]["accepted"], 1);
    assert_eq!(advice["quality"][0]["adjusted_acceptance_bps"], 6666);
    assert_eq!(advice["excluded_profile_runs"], 0);
    assert_eq!(advice["profile_exclusions"], json!({}));
    assert_eq!(advice["quality"][0]["reworked"], 0);
    assert_eq!(advice["quality"][0]["mean_ask_ms"], revised["attempt"]["ask_ms"]);
    assert!(advice["quality"][0]["mean_peak_input_tokens"].as_u64().is_some_and(|n| n > 0), "{advice}");
    assert_eq!(advice["suggestion"]["source"], "w1");
    assert_eq!(advice["suggestion"]["role"], "editor");
    assert_eq!(advice["suggestion"]["session_knowledge_read"], false);
    assert!(advice["explanation"]["ja"].as_str().unwrap().contains("MCP"));
    assert!(advice["explanation"]["en"].as_str().unwrap().contains("MCP"));
    assert!(invoke(&t, &["status", "w2"], true)["attempt"].is_null());

    let config = t.config.join("connections.toml");
    let initial = std::fs::read_to_string(&config).unwrap();
    for changed in [initial.replace("mock-model", "another-model"), initial.replace("file_tools_only = true", "file_tools_only = false")] {
        std::fs::write(&config, changed).unwrap();
        invoke(&t, &["suggest-role", "w2", "--quality"], false);
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
        let stale = invoke(&t, &["suggest-role", "w2", "--quality"], true);
        assert_eq!(stale["excluded_profile_runs"], 1);
        assert_eq!(stale["profile_exclusions"], json!({"changed_profile": 1}));
        assert!(stale["suggestion"].is_null());
        assert_eq!(invoke(&t, &suggest, true)["suggestion"]["role"], "editor");
    }

    std::fs::write(&config, initial.replace("[local]", "[unavailable]")).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let missing = invoke(&t, &["suggest-role", "w2", "--quality"], true);
    assert!(missing["suggestion"].is_null());
    assert_eq!(missing["profile_exclusions"], json!({"plan_unavailable": 1}));

    std::fs::write(&config, initial).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    assert_eq!(invoke(&t, &["suggest-role", "w2", "--quality"], true)["excluded_profile_runs"], 0);

    let source = advice["suggestion"]["source"].as_str().unwrap();
    let next = invoke(&t, &["plan", "w2", "--role-from", source], true);
    assert_eq!(next["plan"]["role"], "editor");
    invoke(&t, &["run", "w2", "--role-from", "w1"], false);
    let result = invoke(&t, &["run", "w2", next["plan"]["role"].as_str().unwrap()], true);
    assert_eq!(result["status"], "delivered");
    assert_eq!(cpt_client::files::read_file_at_most(&p.dir.join("work/summary.md"), 128).unwrap(), b"Approved total: 82 entries");
    cpt::audit::verify(&t.root).unwrap();
}
