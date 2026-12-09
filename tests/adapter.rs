//! The seam between cpt and the agents: every adapter keeps the same promises.
use cpt::adapter::{self, Reach};
use cpt::connect::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn every_agent_has_one_adapter_under_its_own_name() {
    let names: Vec<String> = adapter::all().iter().map(|a| a.describe().name).collect();
    assert_eq!(names, ["claude", "codex", "devin", "grok", "cursor", "agy", "api"]);
    for (a, agent) in adapter::all().iter().zip([Agent::Claude, Agent::Codex, Agent::Devin, Agent::Grok, Agent::Cursor, Agent::Agy, Agent::Api]) {
        let d = a.describe();
        assert_eq!(adapter::for_agent(agent).unwrap().describe(), d);
        adapter::check_describe(&d, true).unwrap();
        assert!(adapter::check_describe(&d, false).is_err(), "{}: a loaded adapter cannot take a built-in name", d.name);
    }
    assert!(adapter::by_name("cpt").is_none());
    assert!(adapter::for_agent(Agent::Wasm).is_none());
}

#[test]
fn an_adapter_refuses_what_it_does_not_know_and_says_no_its_own_way() {
    let cwd = Path::new("/w/b");
    for a in adapter::all() {
        let name = a.describe().name;
        assert_eq!(a.classify("some_tool_nobody_has", &json!({}), cwd).unwrap(), Reach::Unknown, "{name}");
        let no = a.render(Some("closed"));
        let text = format!("{}{}", no.stdout.unwrap_or_default(), no.stderr.unwrap_or_default());
        assert!(text.contains("closed"), "{name}: the reason reaches the agent");
        let yes = a.render(None);
        // Silence, or an allow in the agent's own words (Cursor's hook must say `allow`).
        assert!(yes.exit == 0 && yes.stderr.is_none(), "{name}: an allow lets the call go on");
    }
    // A file tool without a path is an error (the hook refuses), never a pass.
    assert!(adapter::for_agent(Agent::Claude).unwrap().classify("Read", &json!({}), cwd).is_err());
    assert!(adapter::for_agent(Agent::Devin).unwrap().classify("write", &json!({}), cwd).is_err());
}

#[test]
fn the_cpt_tools_are_inside_for_every_agent() {
    let cwd = Path::new("/w/b");
    for a in adapter::all() {
        let name = a.describe().name;
        assert_eq!(a.classify("mcp__cpt__read", &json!({ "path": "x" }), cwd).unwrap(), Reach::Inside, "{name}");
        assert_eq!(a.classify("mcp__gmail__send", &json!({}), cwd).unwrap(), Reach::Connection("gmail".into()), "{name}");
    }
}

#[test]
fn a_spilled_answer_is_read_back_once_and_only_from_the_agents_own_folder() {
    let claude = adapter::by_name("claude").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("agents/self");
    let saved = home.join("projects/x/tool-results/mcp-list_events-1.txt");
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    std::fs::write(&saved, "{\"events\":[{\"id\":\"e1\"}]}").unwrap();
    let note = |p: &std::path::Path| format!("Error: result (266,927 characters) exceeds maximum allowed tokens. Output has been saved to {}. Format: JSON with schema: {{events: array}}", p.display());
    assert_eq!(claude.spilled_result(&note(&saved)).as_deref(), Some(saved.to_str().unwrap()));
    assert_eq!(claude.spilled_result("{\"events\":[]}"), None, "an answer is not a note");
    let body = adapter::read_spilled(claude, &note(&saved), &home).unwrap().unwrap();
    assert!(body.contains("e1"));
    assert!(!saved.exists(), "the compartment's data does not stay behind");
    // A note that names a file elsewhere is not followed.
    let outside = tmp.path().join("secret.txt");
    std::fs::write(&outside, "x").unwrap();
    assert!(adapter::read_spilled(claude, &note(&outside), &home).is_err());
    assert!(outside.exists());
    // An adapter that says nothing of spills: nothing is read.
    assert_eq!(adapter::read_spilled(adapter::by_name("codex").unwrap(), &note(&saved), &home).unwrap(), None);
}
