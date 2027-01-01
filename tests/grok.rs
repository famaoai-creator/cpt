//! The Grok Build adapter: what it writes for a launch, what each tool reaches, and what
//! its sessions used.
use cpt::adapter::builtin::grok::Grok;
use cpt::adapter::{Access, Adapter, Reach, Rules};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn rules() -> Rules {
    let mut servers = serde_json::Map::new();
    servers.insert("cpt".into(), json!({ "command": "/bin/cpt", "args": ["mcp"], "env": { "CPT_SESSION": "b" } }));
    servers.insert("gmail".into(), json!({ "type": "http", "url": "https://mail.example/mcp" }));
    Rules {
        compartment: "b".into(),
        run: "run-1-1".into(),
        root: "/t".into(),
        dir: "/t/b".into(),
        agent_home: "/s/agents/b.grok".into(),
        hook_command: "'/bin/cpt' hook grok".into(),
        hook_env: vec![("CPT_SESSION".into(), "b".into())],
        hidden: vec!["/t/a".into()],
        read_only: vec!["/t/b/inbox".into()],
        servers,
        model: Some("grok-4.7-build".into()),
        effort: Some("high".into()),
        ..Rules::default()
    }
}

#[test]
fn a_launch_keeps_grok_to_the_compartment() {
    let l = Grok.launch(&rules()).unwrap();
    let file = |name: &str| l.files.iter().find(|(p, _)| p.ends_with(name)).map(|(_, t)| t.clone()).unwrap();
    let config: toml::Table = toml::from_str(&file("/.grok/config.toml")).unwrap();
    assert_eq!(config["ui"]["permission_mode"].as_str(), Some("bypassPermissions"), "the hook decides");
    let deny: Vec<&str> = config["permission"]["deny"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for d in ["Bash", "Task", "Read(/t/a/**)", "Edit(/t/a/**)", "Edit(/t/b/inbox/**)", "WebFetch", "WebSearch"] {
        assert!(deny.contains(&d), "{d} in {deny:?}");
    }
    assert_eq!(config["mcp_servers"]["cpt"]["command"].as_str(), Some("/bin/cpt"));
    assert_eq!(config["mcp_servers"]["gmail"]["url"].as_str(), Some("https://mail.example/mcp"));
    assert_eq!(config["compat"]["claude"]["hooks"].as_bool(), Some(false));
    assert_eq!(config["memory_v2"]["enabled"].as_bool(), Some(false));
    assert_eq!(l.files.len(), 1, "managed_config.toml is Grok's console's, not cpt's");
    let managed = &config;
    assert_eq!(config["features"]["managed_config"].as_bool(), Some(false));
    for d in ["Edit(/t/b/.grok/**)", "Edit(/t/b/**/.grok/**)", "Edit(/t/b/.mcp.json)"] {
        assert!(deny.contains(&d), "{d}");
    }
    for e in ["SessionStart", "SessionEnd", "PreToolUse", "Stop"] {
        let cmd = managed["hooks"][e][0]["hooks"][0]["command"].as_str().unwrap();
        let want = if e == "PreToolUse" { "CPT_SESSION='b' '/bin/cpt' hook grok || exit 2" } else { "CPT_SESSION='b' '/bin/cpt' hook grok" };
        assert_eq!(cmd, want, "{e}");
    }
    assert_eq!(managed["hooks"]["PreToolUse"][0]["matcher"].as_str(), Some("*"));
    assert_eq!(managed["hooks"]["PreToolUse"][0]["hooks"][0]["failClosed"].as_bool(), Some(true), "a hook that cannot start denies the call");
    assert_eq!(config["auto_mode"]["enabled"].as_bool(), Some(false));
    assert_eq!(config["default_auto_mode"].as_bool(), Some(false));
    assert_eq!(config["disable_web_search"].as_bool(), Some(true), "web is off in these rules");
    assert_eq!(config["features"]["web_fetch"].as_bool(), Some(false));
    assert_eq!(config["cursor_worker"]["auto_start"].as_bool(), Some(false), "a personal My Machines worker stays off");
    assert_eq!(config["cursor_worker"]["any_repo"].as_bool(), Some(false), "an Enterprise any-repo door stays off");
    assert_eq!(config["worker"]["auto_start"].as_bool(), Some(false));
    assert_eq!(config["worker"]["any_repo"].as_bool(), Some(false));
    let env: std::collections::BTreeMap<_, _> = l.env.iter().cloned().collect();
    assert_eq!(env["HOME"], "/s/agents/b.grok");
    assert_eq!(env["GROK_HOME"], "/s/agents/b.grok/.grok");
    assert_eq!(env["GROK_CLAUDE_HOOKS_ENABLED"], "false");
    assert_eq!(env["GROK_MEMORY"], "0");
    assert_eq!(env["GROK_FOLDER_TRUST"], "0", "cpt's hooks run in every mode");
    // A workflow's script runs commands; a goal starts turns without a limit.
    for (table, var) in [("workflows", "GROK_WORKFLOWS"), ("goal", "GROK_GOAL")] {
        assert_eq!(config[table]["enabled"].as_bool(), Some(false), "{table}");
        assert_eq!(env[var], "0");
    }
    assert_eq!(config["skills"]["paths"], toml::Value::from(vec!["/s/agents/b.grok/skills"]), "where cpt puts the session's skills");
    assert_eq!(l.args, ["--no-memory", "--no-subagents", "--model", "grok-4.7-build", "--reasoning-effort", "high"]);
    assert!(l.notes.iter().any(|n| n.contains("cpt run --llm grok -- login") && n.contains("whoami exits 0")), "{:?}", l.notes);
}

#[test]
fn a_contract_may_not_set_what_cpt_sets() {
    let reserved = Grok.describe().reserved_settings;
    for k in ["hooks", "mcp_servers", "permission", "sandbox", "compat", "ui", "skills", "workflows", "goal"] {
        assert!(reserved.iter().any(|r| r == k), "{k}");
    }
    let mut r = rules();
    r.llm_settings.insert("models".into(), json!({ "default": "x" }));
    assert!(Grok.launch(&r).unwrap().files[0].1.contains("default = \"x\""));
}

#[test]
fn each_tool_reaches_what_it_names() {
    let cwd = Path::new("/t/b");
    let c = |tool: &str, input: Value| Grok.classify(tool, &input, cwd).unwrap();
    for shell in ["run_terminal_command", "Bash", "Shell", "monitor"] {
        assert!(matches!(c(shell, json!({ "command": "ls" })), Reach::Refuse(r) if r.contains("shell")), "{shell}");
    }
    assert_eq!(c("read_file", json!({ "target_file": "../a/x" })), Reach::Files(vec![(Access::Read, PathBuf::from("../a/x"))]));
    assert_eq!(c("Read", json!({ "file_path": "x" })), Reach::Files(vec![(Access::Read, PathBuf::from("x"))]));
    assert_eq!(c("search_replace", json!({ "file_path": "w/o.md" })), Reach::Files(vec![(Access::Write, PathBuf::from("w/o.md"))]));
    assert_eq!(c("write", json!({ "file_path": "w/o.md" })), Reach::Files(vec![(Access::Write, PathBuf::from("w/o.md"))]));
    assert_eq!(c("grep", json!({ "pattern": "x" })), Reach::Files(vec![(Access::Read, PathBuf::from("/t/b"))]));
    assert_eq!(c("list_dir", json!({ "target_directory": "/t/a" })), Reach::Files(vec![(Access::Read, PathBuf::from("/t/a"))]));
    assert_eq!(c("web_fetch", json!({ "url": "https://x" })), Reach::Connection("web".into()));
    assert_eq!(c("cpt__read", json!({})), Reach::Inside);
    assert_eq!(c("mcp__cpt__read", json!({})), Reach::Inside);
    assert_eq!(c("gmail__send", json!({})), Reach::Connection("gmail".into()));
    assert_eq!(c("use_tool", json!({ "tool_name": "gmail__send" })), Reach::Connection("gmail".into()));
    assert_eq!(c("use_tool", json!({ "tool_name": "cpt__read" })), Reach::Inside);
    assert_eq!(c("use_tool", json!({})), Reach::McpServer(None));
    assert!(matches!(c("spawn_subagent", json!({})), Reach::Refuse(_)));
    assert!(matches!(c("send_subagent_message", json!({})), Reach::Refuse(_)));
    assert!(matches!(c("image_gen", json!({})), Reach::Refuse(_)));
    assert!(matches!(c("send_feedback", json!({})), Reach::Refuse(_)));
    assert_eq!(c("todo_write", json!({})), Reach::Inside);
    assert_eq!(c("something_new", json!({})), Reach::Unknown, "a tool cpt does not know is refused by the hook");
    assert!(Grok.classify("read_file", &json!({}), cwd).is_err());
}

#[test]
fn the_tools_of_grok_2_reach_what_they_name_or_are_refused_with_another_way() {
    let c = |tool: &str, input: Value| Grok.classify(tool, &input, Path::new("/t/b")).unwrap();
    assert_eq!(c("GetMcpTools", json!({})), Reach::Inside, "the servers cpt configured, listed");
    assert_eq!(c("GetMcpTools", json!({ "server": "gmail", "toolName": "send" })), Reach::Inside);
    for tool in ["ListMcpResources", "FetchMcpResource"] {
        assert_eq!(c(tool, json!({ "server": "gmail", "uri": "x" })), Reach::McpServer(Some("gmail".into())), "{tool}");
        assert_eq!(c(tool, json!({ "server": "cpt", "uri": "x" })), Reach::Inside, "{tool}");
        for unnamed in [json!({}), json!({ "server": "" }), json!({ "server": 1 })] {
            assert_eq!(c(tool, unnamed), Reach::McpServer(None), "{tool}: every server at once is no server the label allows");
        }
        // Saved where the model says: refused for cpt's server too, whatever the value is.
        for to in [json!("w/x"), json!(""), json!(1)] {
            let r = c(tool, json!({ "server": "cpt", "uri": "x", "downloadPath": to }));
            assert!(matches!(&r, Reach::Refuse(why) if why.contains("downloadPath")), "{tool}: {r:?}");
        }
        assert_eq!(c(tool, json!({ "server": "cpt", "uri": "x", "downloadPath": null })), Reach::Inside);
    }
    for (tool, instead) in [
        ("Delete", "rm in the cpt shell tool"),
        ("Execute", "workflows are off"),
        ("workflow", "workflows are off"),
        ("CreateGoal", "goals are off"),
        ("UpdateGoal", "goals are off"),
        ("update_goal", "goals are off"),
        ("Await", "the cpt shell tool"),
        ("get_command_or_subagent_output", "the cpt shell tool"),
        ("wait_commands_or_subagents", "the cpt shell tool"),
        ("kill_command_or_subagent", "the cpt shell tool"),
    ] {
        let r = c(tool, json!({ "path": "/t/b/x" }));
        assert!(matches!(&r, Reach::Refuse(why) if why.contains(instead)), "{tool}: {r:?}");
    }
}

/// Grok's own rules close cpt's state but for the session's skills: no rule reopens a place
/// inside a closed one, so the state is closed part by part.
#[test]
fn the_sessions_skills_are_the_one_part_of_cpts_state_groks_rules_leave_readable() {
    let mut r = rules();
    // `/s` is a link to `/real/s`: both forms, as cpt gives them.
    r.hidden = vec!["/real/s".into(), "/s".into(), "/t/a".into()];
    r.agent_home_forms = vec!["/s/agents/b.grok".into(), "/real/s/agents/b.grok".into()];
    r.tool_closed_dirs = vec!["/home/.codex".into(), "/s/agents/a".into(), "/real/s/agents/a".into(), "/s/run".into()];
    r.tool_closed_files = vec!["/s/one.json".into(), "/home/.claude.json".into()];
    let config: toml::Table = toml::from_str(&Grok.launch(&r).unwrap().files[0].1).unwrap();
    let deny: Vec<&str> = config["permission"]["deny"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for d in ["Read(/t/a/**)", "Read(/s/agents/a/**)", "Read(/real/s/agents/a/**)", "Read(/s/run/**)", "Read(/s/one.json)"] {
        assert!(deny.contains(&d), "{d} in {deny:?}");
    }
    for home in &r.agent_home_forms {
        for own in [".*", ".*/**", "Library/**"] {
            assert!(deny.contains(&format!("Read({home}/{own})").as_str()), "{home}/{own}: the sign-in, the launch's key and the records");
        }
    }
    for open in ["Read(/s/**)", "Read(/real/s/**)"] {
        assert!(!deny.contains(&open), "{open} would close the skills");
    }
    // A character class makes Grok close the whole folder the rule stands in (2.0.31).
    assert!(!deny.iter().any(|d| d.contains('[')), "{deny:?}");
    // Nothing in the state is written, the skills included.
    for d in ["Edit(/s/**)", "Edit(/real/s/**)"] {
        assert!(deny.contains(&d), "{d}");
    }
    // A home whose name another only starts with is not inside it.
    r.hidden = vec!["/s/agents/b".into()];
    let config = Grok.launch(&r).unwrap().files[0].1.clone();
    assert!(config.contains("Read(/s/agents/b/**)"), "{config}");
}

#[test]
fn groks_own_places_settings_and_keys_are_named() {
    let d = Grok.describe();
    assert_eq!(d.home_private, [".grok/"], "its sign-in and sessions in the person's home");
    assert_eq!(d.own_env, ["GROK_"], "not inherited from the shell that starts cpt");
    assert_eq!(d.credentials, ["XAI_"]);
    assert_eq!(d.skills, ["skills/"]);
    assert_eq!(d.headless_args("do it").unwrap(), ["-p", "do it", "--output-format", "json"]);
    assert_eq!(d.account_commands, ["login", "logout", "whoami"]);
    for allowed in ["login", "logout", "whoami"] {
        assert!(!d.refusals.subcommands.iter().any(|s| s == allowed), "{allowed} stays allowed");
    }
    for allowed in ["--device-auth", "--format", "--oauth"] {
        assert!(!d.refusals.flags.iter().any(|s| s == allowed), "{allowed} stays allowed");
    }
}

#[test]
fn a_failure_says_where_to_sign_in_and_a_used_up_plan_is_a_usage_limit() {
    for e in ["Not signed in. Run `grok login`.", "Authentication required", "use /login"] {
        let why = Grok.explain_failure(&format!("{e} private-detail")).unwrap();
        assert!(
            !why.contains("private-detail") && why.contains("cpt run --llm grok -- login") && why.contains("whoami") && why.contains("Not logged in"),
            "{why}"
        );
    }
    assert_eq!(Grok.explain_failure("connection reset"), None);
    for e in ["You hit your free usage limit.", "You hit your weekly limit.", "You've hit the credit limit for your plan.", "You've hit your spending cap."] {
        let u = Grok.usage_limit(e).expect(e);
        assert_eq!(u, cpt::adapter::UsageLimit::default(), "no message names when it ends");
    }
    for e in ["Rate limit exceeded, retry in 2 s", "context limit reached", "connection reset"] {
        assert_eq!(Grok.usage_limit(e), None, "{e}: a later call works");
    }
}

#[test]
fn a_refusal_is_exit_code_two_with_the_reason() {
    let out = Grok.render(Some("no\nmore"));
    assert_eq!((out.exit, out.stderr.as_deref(), out.stdout), (2, Some("no more"), None));
    assert_eq!(Grok.render(None).exit, 0);
}

#[test]
fn it_publishes_context_windows_and_list_prices() {
    let limits = Grok.describe().model_limits;
    assert!(limits.iter().any(|m| m.model == "grok-4.7-build" && m.context == 500_000 && m.tier.as_deref() == Some("deep")));
    assert!(limits.iter().any(|m| m.model == "grok-4.7-build-fast" && m.tier.as_deref() == Some("fast")));
    let fast = limits.iter().filter(|m| m.tier.as_deref() == Some("fast")).map(|m| m.model.as_str()).collect::<Vec<_>>();
    assert_eq!(fast.first(), Some(&"grok-4.3"), "model_tier=fast defaults to the cheaper id");
    let build = limits.iter().find(|m| m.model == "grok-4.7-build").unwrap();
    let p = build.price.as_ref().unwrap();
    assert_eq!((p.prompt, p.completion, p.cache_read, p.cache_write), (2_000, 6_000, 500, 2_000));
    assert_eq!((p.long_context_from, p.long_scale_halves), (Some(200_000), Some(4)));
}

#[test]
fn what_a_session_used_comes_per_turn_and_model() {
    let file = json!({
        "sessionId": "s1", "updatedAt": "2026-12-05T10:00:00Z", "session": {},
        "turns": [{ "turnNumber": 1, "endedAt": "2026-12-05T10:00:00Z", "modelUsage": {
            "grok-4.7-build": {
                "inputTokens": 17664, "outputTokens": 485, "cachedReadTokens": 8832, "cacheCreationTokens": 100,
                "reasoningTokens": 474, "webSearchRequests": 3, "serviceTier": "priority", "region": "us-east-1", "batch": true
            } } }]
    });
    let lines: Vec<String> = serde_json::to_string_pretty(&file).unwrap().lines().map(str::to_owned).collect();
    let u = Grok.usage(0, ".grok/sessions/x/s1/usage.json", &lines).unwrap();
    assert_eq!(u.len(), 1);
    assert_eq!((u[0].input, u[0].cache_read, u[0].cache_write, u[0].output), (17664 - 8832 - 100, 8832, 100, 485));
    assert_eq!((u[0].conversation.as_deref(), u[0].model.as_deref(), u[0].id.as_deref()), (Some("s1"), Some("grok-4.7-build"), Some("s1:1:grok-4.7-build")));
    assert_eq!(u[0].time, Some(1796464800));
    assert_eq!((u[0].web_searches, u[0].speed.as_deref(), u[0].geo.as_deref(), u[0].batch), (3, Some("priority"), Some("us"), true));
}

#[test]
fn the_grok_cli_is_accepted_and_cursor_agents_build_is_not() {
    let grok = "grok 2.0.15 (f5c6f2a85b5a, public 1.0.106) [unified]";
    assert!(Grok.program_version(grok).is_ok(), "the unified build is Grok");
    assert!(Grok.program_version("grok 1.0.106").is_ok());
    let why = Grok.program_version("2026.12.10-878bda3").unwrap_err();
    assert!(why.contains("cpt run --llm cursor"), "{why}");
    let d = Grok.describe();
    for f in ["--rules", "--system-prompt", "--system-prompt-file", "--tools", "--restore-code", "--memory-flush"] {
        assert!(d.refusals.flags.iter().any(|x| x == f), "{f}");
    }
    for s in ["worker", "clone", "generate-rule", "rule", "memory", "team"] {
        assert!(d.refusals.subcommands.iter().any(|x| x == s), "{s}");
    }
    let mut r = rules();
    r.web = true;
    let l = Grok.launch(&r).unwrap();
    let config: toml::Table = toml::from_str(&l.files[0].1).unwrap();
    assert_eq!(config["disable_web_search"].as_bool(), Some(false));
    assert_eq!(config["features"]["web_fetch"].as_bool(), Some(true));
    let deny: Vec<&str> = config["permission"]["deny"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(!deny.contains(&"WebFetch") && !deny.contains(&"WebSearch"), "{deny:?}");
}
