//! The seam between cpt and the agents: every adapter keeps the same promises.
use cpt::adapter::{self, Reach};
use cpt::connect::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn every_agent_has_one_adapter_under_its_own_name() {
    let names: Vec<String> = adapter::all().iter().map(|a| a.describe().name).collect();
    assert_eq!(names, ["claude", "codex", "devin", "grok", "agy", "api"]);
    for (a, agent) in adapter::all().iter().zip([Agent::Claude, Agent::Codex, Agent::Devin, Agent::Grok, Agent::Agy, Agent::Api]) {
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
        assert!(yes.stdout.is_none() && yes.exit == 0, "{name}: silence lets the call go on");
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
