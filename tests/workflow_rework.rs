//! Exercise Workflow routing with the real CPT store in a disposable compartment.
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use cpt::work::{self, Criterion, Verdict};
use serde_json::Value;
use tree::Tree;

fn setup() -> (Tree, work::Place) {
    setup_goal("Use the Write tool to replace work/report.md with the reviewer feedback verbatim.")
}

fn setup_goal(goal: &str) -> (Tree, work::Place) {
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
        r#"[local]
kind = "llm"
agent = "api"
model = "gemma4:e4b"
settings = { protocol = "openai", file_tools_only = true, url = "http://127.0.0.1:11434/v1", body = { temperature = 0, max_tokens = 512, reasoning_effort = "none" } }
"#,
    );
    tree::write(&t.config, "ext/workflow.toml", "cpt.scopes = [\"demo\"]\n");
    let p = work::Place { root: t.root.clone(), dir: t.root.join("demo"), compartment: cpt::CompartmentId::new("demo").unwrap() };
    t.write("demo/work/report.md", "Draft: 37");
    work::open(&p, goal, vec![Criterion::Artifact("work/report.md".into())], "person:test").unwrap();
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
    let (t, p) = setup();
    let empty = invoke(&t, &["suggest-role", "w1"], true);
    assert_eq!(empty["reason"], "no_match");
    assert_eq!(empty["method"], "trigram");
    assert!(empty["explanation_ja"].as_str().unwrap().contains("受け入れ実績"));
    invoke(&t, &["suggest-role", "w1", "--semantic", "fr"], false);
    invoke(&t, &["suggest-role", "w1", "--semantic", "ja"], false);
    assert_eq!(empty["examined"], 0);
    assert!(empty.get("quality").is_none());
    assert_eq!(invoke(&t, &["suggest-role", "w1", "--quality"], true)["quality"], serde_json::json!([]));
    invoke(&t, &["suggest-role", "w1", "--unknown"], false);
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
#[ignore = "uses local Ollama gemma4:e4b to revise a synthetic draft"]
fn local_model_revises_the_routed_work() {
    let (t, p) = setup();
    review(&p);
    let plan = workflow(&t, "plan", "editor", true);
    assert_eq!(plan["plan"]["role"], "editor");
    let revised = workflow(&t, "run", "editor", true);
    assert_eq!(revised["status"], "delivered");
    assert_eq!(revised["attempt"]["ref"], plan["attempt"]["ref"]);
    assert!(std::fs::read_to_string(p.dir.join("work/report.md")).unwrap().trim() == "Verified sample: 37 responses");
    assert!(revised["attempt"]["ask_ms"].is_number());
    println!("editor ask_ms={}", revised["attempt"]["ask_ms"]);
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
    println!("{advice}");
    assert_eq!(advice["quality"][0]["accepted"], 1);
    assert_eq!(advice["quality"][0]["adjusted_acceptance_bps"], 6666);
    assert_eq!(advice["excluded_profile_runs"], 0);
    assert_eq!(advice["profile_exclusions"], serde_json::json!({}));
    assert_eq!(advice["quality"][0]["reworked"], 0);
    assert_eq!(advice["quality"][0]["mean_ask_ms"], revised["attempt"]["ask_ms"]);
    assert!(advice["quality"][0]["mean_peak_input_tokens"].as_u64().is_some_and(|n| n > 0));
    assert_eq!(advice["suggestion"]["source"], "w1");
    assert_eq!(advice["suggestion"]["role"], "editor");
    assert_eq!(advice["suggestion"]["session_knowledge_read"], false);
    assert!(invoke(&t, &["status", "w2"], true)["attempt"].is_null());
    let config = t.config.join("connections.toml");
    let initial = std::fs::read_to_string(&config).unwrap();
    for changed in [initial.replace("gemma4:e4b", "another-model"), initial.replace("file_tools_only = true", "file_tools_only = false")] {
        std::fs::write(&config, changed).unwrap();
        invoke(&t, &["suggest-role", "w2", "--quality"], false);
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
        let stale = invoke(&t, &["suggest-role", "w2", "--quality"], true);
        assert_eq!(stale["excluded_profile_runs"], 1);
        assert_eq!(stale["profile_exclusions"], serde_json::json!({"changed_profile": 1}));
        assert!(stale["suggestion"].is_null());
        assert_eq!(invoke(&t, &suggest, true)["suggestion"]["role"], "editor");
    }
    std::fs::write(&config, initial.replace("[local]", "[unavailable]")).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let missing = invoke(&t, &["suggest-role", "w2", "--quality"], true);
    assert!(missing["suggestion"].is_null());
    assert_eq!(missing["profile_exclusions"], serde_json::json!({"plan_unavailable": 1}));
    std::fs::write(&config, initial).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    assert_eq!(invoke(&t, &["suggest-role", "w2", "--quality"], true)["excluded_profile_runs"], 0);
    let source = advice["suggestion"]["source"].as_str().unwrap();
    let next = invoke(&t, &["plan", "w2", "--role-from", source], true);
    assert_eq!(next["plan"]["role"], "editor");
    invoke(&t, &["run", "w2", "--role-from", "w1"], false);
    let result = invoke(&t, &["run", "w2", next["plan"]["role"].as_str().unwrap()], true);
    assert_eq!(result["status"], "delivered");
    assert!(cpt_client::files::read_file_at_most(&p.dir.join("work/summary.md"), 128).unwrap() == b"Approved total: 82 entries");
    println!("next ask_ms={}", result["attempt"]["ask_ms"]);
    cpt::audit::verify(&t.root).unwrap();
}

#[test]
#[ignore = "requires local Gemma, cpt-local-ai and Apple embeddings"]
fn semantic_role_for_japanese_paraphrase() {
    let (t, p) = setup_goal("毎月の販売実績を集計してレポートを作成");
    let worker = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/cpt-apple-ai").canonicalize().unwrap();
    tree::package_exe("cpt-local-ai");
    tree::write(&t.config, "ext/workflow.toml", &format!("semantic_worker = {:?}\ncpt.scopes = [\"demo\"]\n", worker));
    work::evidence(&p, "w1", 0, "draft", "writer").unwrap();
    work::deliver(&p, "w1", "draft", "writer").unwrap();
    work::verdict(
        &p,
        "w1",
        Verdict::Rework,
        "Use the Write tool to replace work/report.md with the exact text between brackets (exclude brackets): [Sales total: 82]",
        "person:test",
    )
    .unwrap();
    workflow(&t, "plan", "editor", true);
    workflow(&t, "run", "editor", true);
    assert!(cpt_client::files::read_file_at_most(&p.dir.join("work/report.md"), 128).unwrap() == b"Sales total: 82");
    work::verdict(&p, "w1", Verdict::Accept, "", "person:test").unwrap();
    for goal in ["売上の月次報告をまとめる", "採用面接の日程を調整する"] {
        work::open(&p, goal, vec![Criterion::Artifact("work/new.md".into())], "person:test").unwrap();
    }
    assert!(invoke(&t, &["suggest-role", "w2"], true)["suggestion"].is_null());
    let result = invoke(&t, &["suggest-role", "w2", "--quality", "--semantic", "ja"], true);
    println!("{result}");
    assert_eq!(result["method"], "semantic");
    assert_eq!(result["suggestion"]["role"], "editor");
    assert!(result["explanation_ja"].as_str().unwrap().contains("意味"));
    let negative = invoke(&t, &["suggest-role", "w3", "--semantic", "ja"], true);
    println!("{negative}");
    assert!(negative["suggestion"].is_null());
}
