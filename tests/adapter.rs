//! The seam between cpt and the agents: every adapter keeps the same promises.
use cpt::adapter::{self, Reach};
use cpt::connect::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn every_agent_has_one_adapter_under_its_own_name() {
    let names: Vec<String> = adapter::all().iter().map(|a| a.describe().name).collect();
    assert_eq!(names, ["claude", "codex", "devin", "grok", "cursor", "agy", "api"]);
    for (a, agent) in adapter::all().iter().zip([
        Agent::Builtin("claude"),
        Agent::Builtin("codex"),
        Agent::Builtin("devin"),
        Agent::Builtin("grok"),
        Agent::Builtin("cursor"),
        Agent::Builtin("agy"),
        Agent::Builtin("api"),
    ]) {
        let d = a.describe();
        assert_eq!(adapter::for_agent(agent).unwrap().describe(), d);
        adapter::check_describe(&d, true).unwrap();
        assert!(adapter::check_describe(&d, false).is_err(), "{}: a loaded adapter cannot take a built-in name", d.name);
    }
    assert!(adapter::by_name("cpt").is_none());
    assert!(adapter::for_agent(Agent::Wasm).is_none());
}

#[test]
fn an_adapter_names_its_home_places_only_inside_the_home() {
    let mut d = adapter::by_name("claude").unwrap().describe();
    assert_eq!(d.home_private, [".claude/", ".claude.json"]);
    d.name = "my-agent".into();
    d.home_suffix = ".my-agent".into();
    d.program_var = "CPT_MY_AGENT".into();
    adapter::check_describe(&d, false).unwrap();
    for bad in ["../.ssh/", "/etc/passwd", "", "/", ".", ".config/*"] {
        d.home_private = vec![bad.into()];
        let e = adapter::check_describe(&d, false).unwrap_err();
        assert!(e.contains("home place") && e.contains("relative to the home"), "{bad}: {e}");
    }
}

#[test]
fn a_loaded_adapter_takes_no_name_cpt_gives_a_meaning() {
    // A loaded adapter is described as a built-in would be, under a name of its own.
    let mut d = adapter::by_name("claude").unwrap().describe();
    d.home_suffix = ".my-agent".into();
    d.program_var = "CPT_MY_AGENT".into();
    d.name = "my-agent".into();
    adapter::check_describe(&d, false).unwrap();
    // Every sign-in's connectors (`chatgpt` was once missed), cpt's own names and a kind.
    let mut taken: Vec<String> = cpt::hosted::kinds();
    assert!(taken.iter().any(|k| k == "chatgpt") && taken.iter().any(|k| k == "claude-ai"), "{taken:?}");
    taken.extend(cpt::connect::built_in_names().into_iter().map(str::to_owned));
    taken.push("llm".into());
    for name in taken {
        assert!(cpt::connect::reserved(&name) || name == "llm", "{name}");
        d.name = name.clone();
        let e = adapter::check_describe(&d, false).unwrap_err();
        // It says what happened and how to fix it.
        assert!(e.contains(&format!("'{name}' is taken")) && e.contains("another name in its Describe"), "{name}: {e}");
    }
}

#[test]
fn every_rule_of_a_launch_is_set_by_the_plan_not_left_to_its_default() {
    // `run::plan` fills `Rules` field by field and leaves only the sign-ins to their default
    // (off), which `Rules::allow_sign_ins` then sets. A field added to `Rules` would be left
    // off without a word: a limit that defaults to off would open what it should close.
    // Adding one: set it in `run::plan`, then add it here.
    let r = adapter::Rules { no_shell: true, no_subagents: true, ..Default::default() };
    let mut fields: Vec<String> = serde_json::to_value(&r).unwrap().as_object().unwrap().keys().cloned().collect();
    fields.sort();
    let mut known = vec![
        "no_shell",
        "no_subagents",
        "compartment",
        "run",
        "root",
        "dir",
        "agent_home",
        "agent_home_forms",
        "hook_command",
        "hook_env",
        "closed",
        "reopened",
        "hidden",
        "read_only",
        "granted",
        "tool_closed_dirs",
        "tool_closed_files",
        "hosts",
        "web",
        "servers",
        "llm_settings",
        "run_dir",
        "model",
        "effort",
        // Left to `Rules::allow_sign_ins`.
        "claude_ai",
        "chatgpt",
    ];
    known.sort();
    assert_eq!(fields, known, "a field of Rules is new or gone: set it in run::plan (not by its default), then list it here");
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
    assert!(adapter::for_agent(Agent::Builtin("claude")).unwrap().classify("Read", &json!({}), cwd).is_err());
    assert!(adapter::for_agent(Agent::Builtin("devin")).unwrap().classify("write", &json!({}), cwd).is_err());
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
    let note = |p: &std::path::Path| {
        format!(
            "Error: result (266,927 characters) exceeds maximum allowed tokens. Output has been saved to {}. Format: JSON with schema: {{events: array}}",
            p.display()
        )
    };
    assert_eq!(claude.spilled_result(&note(&saved)).as_deref(), Some(saved.to_str().unwrap()));
    let persisted = format!("<persisted-output>\nOutput too large (62.5KB). Full output saved to: {}\nPreview:", saved.display());
    assert_eq!(claude.spilled_result(&persisted).as_deref(), Some(saved.to_str().unwrap()));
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

/// How the eval suite runs one prompt headless is the adapter's to say, for a built-in name
/// and for a connection alike; an agent with no such run says so.
#[test]
fn the_arguments_of_a_headless_run_are_the_adapters() {
    let config = tempfile::tempdir().unwrap();
    std::fs::write(config.path().join("connections.toml"), "[x]\nkind = \"llm\"\nagent = \"codex\"\n").unwrap();
    let args = |llm: &str| adapter::of_llm(config.path(), llm).unwrap().describe().headless_args("hello");
    assert_eq!(args("claude").unwrap(), ["-p", "hello", "--permission-mode", "acceptEdits", "--output-format", "json"]);
    assert_eq!(args("x").unwrap(), ["exec", "--skip-git-repo-check", "hello"], "a connection runs its agent's");
    assert_eq!(args("devin").unwrap(), ["-p", "hello"]);
    assert_eq!(args("grok").unwrap(), ["-p", "hello", "--output-format", "json"]);
    assert!(args("cursor").is_none());
    assert!(adapter::of_llm(config.path(), "nobody").unwrap_err().contains("no LLM 'nobody'"));
}

/// The set of agents is the adapter registry's, not a list in the core: `agent = "<name>"`
/// names a built-in adapter, the names a label allows without a connection are those whose
/// agent signs in by itself, and a name no adapter has is refused with the ones there are.
#[test]
fn the_agents_are_the_adapter_registrys() {
    use cpt::connect::{self, Connections, Kind};
    // An adapter may name subcommands only: with an option or a prompt there, sessions that
    // died would be recorded as ended.
    let mut d = adapter::by_name("devin").unwrap().describe();
    adapter::check_describe(&d, true).unwrap();
    for bad in ["-p", "", "write it"] {
        d.account_commands = vec![bad.into()];
        assert!(adapter::check_describe(&d, true).unwrap_err().contains("account command"), "{bad:?}");
    }
    let signs_in: Vec<String> = adapter::all().iter().map(|a| a.describe()).filter(|d| d.sign_in).map(|d| d.name).collect();
    assert_eq!(connect::built_in_llms(), signs_in);
    assert_eq!(signs_in, ["claude", "codex", "devin", "grok", "cursor", "agy"], "the names configurations already use");
    assert!(!connect::built_in_llms().contains(&"api"), "the API agent needs a connection");
    for name in adapter::builtin_names() {
        let a = Agent::named(name).unwrap();
        assert_eq!(a.name(), *name);
        assert_eq!(a.to_string(), adapter::by_name(name).unwrap().describe().display);
        let c = Connections::parse(&format!("[x]\nkind = \"llm\"\nagent = \"{name}\"\n")).unwrap();
        assert!(matches!(c.kind("x"), Some(Kind::Llm { agent, .. }) if agent == a), "{name}");
    }
    // No agent named: the adapters' default, as before.
    let c = Connections::parse("[x]\nkind = \"llm\"\n").unwrap();
    assert!(matches!(c.kind("x"), Some(Kind::Llm { agent: Agent::Builtin("claude"), .. })));
    let e = Connections::parse("[x]\nkind = \"llm\"\nagent = \"gemini\"\n").unwrap_err().to_string();
    assert!(e.contains("unknown agent \"gemini\"") && e.contains("codex"), "{e}");
    assert_eq!(serde_json::to_value(Agent::Builtin("codex")).unwrap(), json!("codex"));
}

/// How a call to an LLM's API is written and read is the adapter crate's (`llm_api`), not
/// the core's: each protocol names its own path and headers, the connection's headers come
/// first and win, and a protocol cpt does not know is refused.
#[test]
fn the_wire_protocols_are_the_adapter_crates() {
    use cpt::adapter::llm_api::{protocol, Call, Endpoint, PROTOCOLS};
    let mut e = Endpoint { url: "https://x".into(), model: "m".into(), max_tokens: 10, auth: "x-api-key".into(), ..Endpoint::default() };
    for name in PROTOCOLS {
        let p = protocol(name).unwrap();
        let (url, body) = p.request(&e, "sys", &[], &[p.user("hi")]);
        assert!(url.starts_with("https://x/") && body["model"] == "m", "{name}: {url} {body}");
        let done = p.results(&[(Call { id: "c1".into(), name: "Read".into(), input: json!({}) }, "out".into(), false)]);
        assert!(done[0].to_string().contains("c1"), "{name}");
    }
    assert!(protocol("smoke-signals").err().is_some_and(|e| e.contains("unknown protocol")));
    let h = protocol("anthropic").unwrap().headers(&e, Some("k"));
    assert_eq!(h.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["anthropic-version", "x-api-key"]);
    e.headers.insert("Anthropic-Version".into(), json!("2099-01-01"));
    e.auth = "bearer".into();
    let h = protocol("anthropic").unwrap().headers(&e, Some("k"));
    assert_eq!(h, [("Anthropic-Version".to_owned(), "2099-01-01".to_owned()), ("authorization".to_owned(), "Bearer k".to_owned())]);
    let r = protocol("openai")
        .unwrap()
        .reply(
            &json!({ "choices": [{ "message": { "content": "done" } }], "usage": { "prompt_tokens": 5, "completion_tokens": 2 } }),
            "conv",
            1,
            Some("run-1".into()),
        )
        .unwrap();
    assert_eq!((r.text.as_str(), r.usage.input, r.usage.run.as_deref()), ("done", 5, Some("run-1")));
}

/// The files agents load by themselves are the adapters' to declare: what each agent was seen
/// to load at its start (a probe on 2026-12-10: a codeword in each candidate file, the agent
/// asked for the codewords it was given; runs with fewer files for what a file found first
/// might hide). Skills, subagents and commands are loaded on use and were not probed.
#[test]
fn each_adapter_declares_the_instruction_files_its_agent_was_seen_to_load() {
    let seen: &[(&str, &[&str])] = &[
        ("claude", &["CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md", ".claude/rules", ".claude/skills", ".claude/agents", ".claude/commands"]),
        ("codex", &["AGENTS.md", "AGENTS.override.md", ".agents/skills"]),
        ("cursor", &[".cursorrules", ".cursor/rules", "AGENTS.md", "CLAUDE.md", "CLAUDE.local.md"]),
        ("devin", &["AGENTS.md", "AGENT.md", "CLAUDE.md", ".windsurfrules", ".cursor/rules"]),
        (
            "grok",
            &[
                "AGENTS.md",
                "AGENT.md",
                "CLAUDE.md",
                "CLAUDE.local.md",
                ".claude/CLAUDE.md",
                ".claude/CLAUDE.local.md",
                ".claude/rules",
                ".cursorrules",
                ".cursor/rules",
                ".grok/rules",
            ],
        ),
        ("agy", &["GEMINI.md", "AGENTS.md"]),
        ("api", &[]),
    ];
    for (name, files) in seen {
        let d = adapter::for_agent(Agent::Builtin(name)).unwrap().describe();
        assert_eq!(d.instructions, files.iter().map(|f| f.to_string()).collect::<Vec<_>>(), "{name}");
    }
    // Every one is looked for, whichever agent runs.
    let all = cpt::hook::instruction_names();
    assert!(seen.iter().flat_map(|(_, f)| f.iter()).all(|f| all.iter().any(|n| n == f)));
}

/// The context windows cpt knows without `models.toml` are the ones the adapters publish
/// (Claude Code's adapter, the Claude models').
#[test]
fn the_default_context_windows_are_the_ones_the_adapters_publish() {
    let limits = cpt::context::Limits::default();
    let published: Vec<adapter::ModelLimit> = adapter::all().iter().flat_map(|a| a.describe().model_limits).collect();
    assert!(published.iter().any(|m| m.model.starts_with("claude-")), "the Claude adapter publishes its models");
    for m in &published {
        let l = limits.of(&m.model).unwrap();
        assert_eq!((l.context, l.output, l.source.as_str()), (m.context, m.output, "builtin"), "{}", m.model);
    }
    assert!(adapter::by_name("codex").unwrap().describe().model_limits.iter().all(|m| !m.model.starts_with("claude-")));
}

/// An adapter that does not say where its agent loads MCP servers from (a module built
/// before cpt asked answers `None`) is not launched: cpt cannot tell whether the agent
/// would start servers besides its own.
#[test]
fn an_adapter_that_does_not_say_where_its_agent_loads_mcp_servers_is_refused() {
    #[derive(Debug)]
    struct Silent;
    impl adapter::Adapter for Silent {
        fn describe(&self) -> adapter::Describe {
            adapter::Describe { mcp: None, ..adapter::by_name("claude").unwrap().describe() }
        }
        fn launch(&self, r: &adapter::Rules) -> Result<adapter::Launch, String> {
            adapter::by_name("claude").unwrap().launch(r)
        }
        fn classify(&self, tool: &str, input: &serde_json::Value, cwd: &Path) -> Result<Reach, String> {
            adapter::by_name("claude").unwrap().classify(tool, input, cwd)
        }
        fn render(&self, deny: Option<&str>) -> adapter::HookOut {
            adapter::by_name("claude").unwrap().render(deny)
        }
        fn hosted(&self) -> Option<adapter::hosted::Hosted> {
            adapter::by_name("claude").unwrap().hosted()
        }
    }
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    // The same adapter, saying where: a clean folder starts.
    cpt::run::other_mcp_servers(t.path(), t.path(), adapter::by_name("claude").unwrap(), &home).unwrap();
    let err = cpt::run::other_mcp_servers(t.path(), t.path(), &Silent, &home).unwrap_err();
    assert!(err.contains("does not say where"), "{err}");
}

#[test]
fn adapter_inventory_reports_invalid_configuration_alongside_builtins() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(cpt::connect::CONNECTIONS_FILE), "[invalid").unwrap();
    let inventory = adapter::inventory(Some(dir.path()));
    assert_eq!(inventory.adapters.len(), adapter::all().len());
    assert_eq!(inventory.errors.len(), 1);
}
