//! The Antigravity CLI adapter: what it writes for a launch, what each tool reaches, and
//! its hooks' payloads read as Claude Code's.
use cpt::adapter::builtin::agy::Agy;
use cpt::adapter::{Access, Adapter, Reach, Rules};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn rules() -> Rules {
    let mut servers = serde_json::Map::new();
    servers.insert("cpt".into(), json!({ "command": "/bin/cpt", "args": ["mcp"] }));
    Rules {
        compartment: "b".into(),
        dir: "/t/b".into(),
        agent_home: "/s/agents/b.agy".into(),
        hook_command: "'/bin/cpt' hook agy".into(),
        hook_env: vec![("CPT_SESSION".into(), "b".into())],
        hidden: vec!["/t/a".into()],
        read_only: vec!["/t/b/inbox".into()],
        servers,
        model: Some("gemini-4-neon".into()),
        effort: Some("high".into()),
        ..Rules::default()
    }
}

#[test]
fn a_launch_keeps_antigravity_to_the_compartment() {
    let l = Agy.launch(&rules()).unwrap();
    let file = |name: &str| -> Value { serde_json::from_str(&l.files.iter().find(|(p, _)| p.ends_with(name)).unwrap().1).unwrap() };
    let s = file("/.gemini/antigravity-cli/settings.json");
    let deny: Vec<&str> = s["permissions"]["deny"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for d in ["command(*)", "read_url(*)", "read_file(/t/a)", "write_file(/t/a)", "write_file(/t/b/inbox)", "write_file(/t/b/.agents)"] {
        assert!(deny.contains(&d), "{d} in {deny:?}");
    }
    assert_eq!(s["model"], "gemini-4-neon");
    assert_eq!(s["includeDefaultCustomizations"], false);
    assert_eq!(s["disableTelemetry"], true);
    let mut r_web = rules();
    r_web.web = true;
    let l_web = Agy.launch(&r_web).unwrap();
    let s_web: Value = serde_json::from_str(&l_web.files.iter().find(|(p, _)| p.ends_with("/.gemini/antigravity-cli/settings.json")).unwrap().1).unwrap();
    let deny_web: Vec<&str> = s_web["permissions"]["deny"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(deny_web.contains(&"command(*)") && !deny_web.contains(&"read_url(*)"), "{deny_web:?}");
    let h = file("/.gemini/config/hooks.json");
    let pre = h["cpt"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
    assert!(pre.starts_with("CPT_SESSION='b' '/bin/cpt' hook agy || printf"), "{pre}");
    // A hook that cannot run refuses.
    let out = std::process::Command::new("/bin/sh").args(["-c", &pre.replace("'/bin/cpt'", "'/nonexistent/cpt'")]).output().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["decision"], "deny");
    assert_eq!(h["cpt"]["Stop"][0]["command"], "CPT_SESSION='b' '/bin/cpt' hook agy");
    assert!(h["cpt"]["Stop"].is_array() && h["cpt"]["SessionStart"].is_array());
    assert_eq!(file("/.gemini/config/mcp_config.json")["mcpServers"]["cpt"]["command"], "/bin/cpt");
    assert_eq!(l.env, [("HOME".to_owned(), "/s/agents/b.agy".to_owned()), ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_owned(), "true".to_owned())]);
    assert_eq!(l.args, ["--dangerously-skip-permissions", "--effort", "high"]);
}

#[test]
fn each_tool_reaches_what_it_names() {
    let cwd = Path::new("/t/b");
    let c = |tool: &str, a: Value| Agy.classify(tool, &a, cwd).unwrap();
    for t in ["run_command", "manage_task"] {
        assert!(matches!(c(t, json!({ "CommandLine": "ls" })), Reach::Refuse(r) if r.contains("shell")), "{t}");
    }
    for t in ["invoke_subagent", "browser_subagent", "define_subagent", "send_message", "swarm", "run_workflow", "schedule"] {
        assert!(matches!(c(t, json!({})), Reach::Refuse(_)), "{t}");
    }
    for t in ["update_steps", "ask_question", "exit_plan_mode"] {
        assert_eq!(c(t, json!({})), Reach::Inside, "{t}");
    }
    assert_eq!(c("view_file", json!({ "AbsolutePath": "/t/a/x" })), Reach::Files(vec![(Access::Read, PathBuf::from("/t/a/x"))]));
    assert_eq!(c("read_file", json!({ "Path": "x" })), Reach::Files(vec![(Access::Read, PathBuf::from("x"))]));
    assert_eq!(c("write_to_file", json!({ "TargetFile": "/t/b/w.md" })), Reach::Files(vec![(Access::Write, PathBuf::from("/t/b/w.md"))]));
    assert_eq!(c("edit_file", json!({ "Path": "/t/b/w.md" })), Reach::Files(vec![(Access::Write, PathBuf::from("/t/b/w.md"))]));
    assert_eq!(c("grep_search", json!({ "Query": "x" })), Reach::Files(vec![(Access::Read, PathBuf::from("/t/b"))]));
    assert_eq!(c("list_dir", json!({ "DirectoryPath": "/t/a" })), Reach::Files(vec![(Access::Read, PathBuf::from("/t/a"))]));
    assert_eq!(c("search_web", json!({ "query": "x" })), Reach::Connection("web".into()));
    assert!(matches!(c("generate_image", json!({})), Reach::Refuse(r) if r.contains("cpt generate")));
    assert_eq!(c("mcp_tool", json!({ "ServerName": "cpt" })), Reach::Inside);
    assert_eq!(c("mcp_tool", json!({ "ServerName": "gmail" })), Reach::McpServer(Some("gmail".into())));
    assert_eq!(c("something_new", json!({})), Reach::Unknown);
    let out = Agy.render(Some("no"));
    assert_eq!(serde_json::from_str::<Value>(&out.stdout.unwrap()).unwrap(), json!({ "decision": "deny", "reason": "no" }));
}

/// The hook reads Antigravity's payload (`toolCall {name, args}`) as Claude Code's, and
/// refuses what the compartment closes.
#[test]
fn its_hook_payload_is_checked_like_any_other() {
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
    w("b/.label.toml", "compartment = \"b\"\nallow = [\"agy\"]\n");
    let env = cpt::hook::HookEnv { session: Some("b"), ..Default::default() };
    let call = |name: &str, args: Value| {
        let input = json!({ "hookEventName": "PreToolUse", "conversationId": "c1", "cwd": root.join("b"), "toolCall": { "name": name, "args": args } });
        cpt::hook::check(&Agy, &input.to_string(), &env, &root.join("b"))
    };
    let r = call("view_file", json!({ "AbsolutePath": root.join("a/secret.md") })).expect("refused");
    assert!(r.contains("compartment") || r.contains("'a'") || r.contains("compartment"), "{r}");
    assert!(call("run_command", json!({ "CommandLine": "ls" })).unwrap().contains("shell"));
    assert_eq!(call("view_file", json!({ "AbsolutePath": root.join("b/.label.toml") })), None);
}

/// What a conversation used is read from its transcript, one model call per line.
#[test]
fn what_a_conversation_used_comes_from_its_transcript() {
    let lines: Vec<String> = [
        json!({ "step_index": 0, "source": "USER", "type": "USER_INPUT", "content": "x" }),
        json!({ "step_index": 1, "source": "MODEL", "created_at": "2026-12-05T14:27:38Z", "model": "gemini-4-neon-high", "input_tokens": 2182, "cache_read_tokens": 7797, "output_tokens": 418 }),
    ]
    .iter()
    .map(Value::to_string)
    .collect();
    let file = ".gemini/antigravity-cli/brain/c-1/.system_generated/logs/transcript_full.jsonl";
    let u = Agy.usage(0, file, &lines).unwrap();
    assert_eq!(u.len(), 1);
    assert_eq!((u[0].input, u[0].cache_read, u[0].output), (2182, 7797, 418));
    assert_eq!((u[0].conversation.as_deref(), u[0].id.as_deref(), u[0].model.as_deref()), (Some("c-1"), Some("c-1:1"), Some("gemini-4-neon-high")));
    assert_eq!(u[0].time, Some(1796480858));

    let rich = json!({
        "step_index": 2, "source": "MODEL", "created_at": "2026-12-16T04:00:00Z", "model": "gemini-4-neon-xhigh",
        "input_tokens": 1000, "cache_read_tokens": 200, "cache_write_tokens": 300, "output_tokens": 50,
        "grounding_queries": 2, "region": "us-central1", "batch": true
    })
    .to_string();
    let u2 = Agy.usage(0, file, &[rich]).unwrap();
    assert_eq!((u2[0].cache_write, u2[0].web_searches, u2[0].geo.as_deref(), u2[0].batch), (300, 2, Some("us-central1"), true));
}

#[test]
fn it_publishes_context_windows_list_prices_and_recent_features() {
    let d = Agy.describe();
    assert!(d.efforts.iter().any(|e| e == "none"), "{:?}", d.efforts);
    assert_eq!(d.skills, [".gemini/config/skills/"]);
    assert_eq!(d.own_env, ["AGY_"]);
    assert_eq!(d.headless, ["-p", "{prompt}", "--output-format", "json"]);
    assert_eq!(d.memory, [".gemini/antigravity-cli/brain/"]);
    assert_eq!(d.home_private, [".gemini/"]);
    for k in ["agentMode", "effort", "enableTerminalSandbox", "sandboxProxy", "disableTelemetry", "orchestrator", "customModels"] {
        assert!(d.reserved_settings.iter().any(|r| r == k), "{k}");
    }
    for s in ["agentview", "server"] {
        assert!(d.refusals.subcommands.iter().any(|x| x == s), "{s}");
    }
    for f in ["--hub", "--hub-port", "--server", "--log-file", "--cli_log_file", "--cli-dir-name", "--cloud-code-endpoint"] {
        assert!(d.refusals.flags.iter().any(|x| x == f), "{f}");
    }
    let limits = d.model_limits;
    assert_eq!(limits.len(), 15);
    assert!(limits.iter().any(|m| m.model == "gemini-4-carbon" && m.context == 1_048_576 && m.output == Some(65_536) && m.tier.as_deref() == Some("deep")));
    assert!(limits.iter().any(|m| m.model == "gemini-4-neon" && m.tier.as_deref() == Some("balanced")));
    let fast = limits.iter().filter(|m| m.tier.as_deref() == Some("fast")).map(|m| m.model.as_str()).collect::<Vec<_>>();
    assert_eq!(fast.first(), Some(&"gemini-helium"), "model_tier=fast defaults to Gemini Helium");
    assert!(fast.contains(&"gemini-4-hydrogen"), "{fast:?}");
    let helium = limits.iter().find(|m| m.model == "gemini-helium").unwrap();
    assert_eq!((helium.context, helium.output), (1_048_576, Some(65_536)));
    let hp = helium.price.as_ref().unwrap();
    assert_eq!((hp.prompt, hp.completion, hp.cache_read, hp.cache_write), (1_500, 7_500, 75, 1_875));
    assert_eq!((hp.cache_write_1h, hp.long_context_from, hp.long_scale_halves), (None, None, None));
    let orch_neon = limits.iter().find(|m| m.model == "gemini-pro-orchestrator-neon").unwrap();
    assert_eq!((orch_neon.tier.as_deref(), orch_neon.context, orch_neon.price.is_none()), (Some("balanced"), 1_048_576, true));
    let orch_carbon = limits.iter().find(|m| m.model == "gemini-pro-orchestrator").unwrap();
    assert_eq!((orch_carbon.tier.as_deref(), orch_carbon.context, orch_carbon.price.is_none()), (Some("deep"), 1_048_576, true));
    let opus = limits.iter().find(|m| m.model == "claude-opus-5-5").unwrap();
    assert_eq!((opus.tier.as_deref(), opus.context, opus.output), (Some("deep"), 1_000_000, Some(128_000)));
    assert_eq!(opus.price.as_ref().unwrap().cache_write_1h, Some(8_000));
    let sonnet = limits.iter().find(|m| m.model == "claude-sonnet-5-5").unwrap();
    assert_eq!((sonnet.tier.as_deref(), sonnet.context, sonnet.output), (Some("balanced"), 1_000_000, Some(128_000)));
    assert_eq!(sonnet.price.as_ref().unwrap().cache_write_1h, Some(4_000));
    let claude_limits = cpt::adapter::builtin::claude::Claude.describe().model_limits;
    for m in limits.iter().filter(|m| m.model.starts_with("claude-")) {
        let canonical = claude_limits.iter().find(|c| c.model == m.model).expect("partner Claude model exists in Claude adapter");
        assert_eq!(m, canonical, "{}", m.model);
    }
    let neon = limits.iter().find(|m| m.model == "gemini-4-neon").unwrap();
    let p = neon.price.as_ref().unwrap();
    assert_eq!((p.prompt, p.completion, p.cache_read, p.cache_write), (3_000, 15_000, 150, 3_750));
    assert_eq!((p.long_context_from, p.long_scale_halves), (None, None));
    let pro = limits.iter().find(|m| m.model == "gemini-3.1-pro").unwrap();
    assert_eq!(pro.price.as_ref().unwrap().long_context_from, Some(200_001));

    let hint = Agy.explain_failure("Not logged in. Run agy login. private-detail").unwrap();
    assert!(hint.contains("cpt run --llm agy") && !hint.contains("-- login") && !hint.contains("private-detail"));
    assert!(Agy.explain_failure("rate limit").is_none());
    assert_eq!(Agy.usage_limit("5-hour usage limit reached").map(|l| l.resets), Some(None));
    assert_eq!(Agy.usage_limit("NON_RETRYABLE_QUOTA_EXCEEDED · resets 4:30pm").map(|l| l.resets), Some(Some((16, 30))));
    assert!(Agy.usage_limit("network error").is_none());
}

#[test]
fn media_job_and_hook_allow_only_image_generation_and_job_inputs() {
    let job = Agy.media_job("image").expect("agy supports image media_job");
    assert!(job.accepts_reference);
    assert!(Agy.media_job("video").is_none());

    let call = |name: &str, args: Value| {
        Agy.check_media_tool(&json!({
            "hookEventName": "PreToolUse",
            "cwd": "/job/work",
            "toolCall": { "name": name, "args": args }
        }))
    };

    assert_eq!(call("generate_image", json!({ "Prompt": "sunset" })), None);
    assert_eq!(call("invoke_subagent", json!({ "TypeName": "image-generator", "Prompt": "sunset" })), None);
    assert_eq!(call("read_file", json!({ "Path": "prompt.txt" })), None);
    assert_eq!(call("read_file", json!({ "Path": "./reference.png" })), None);
    assert_eq!(call("view_file", json!({ "AbsolutePath": "/job/work/prompt.txt" })), None);
    assert_eq!(call("view_file", json!({ "AbsolutePath": "/job/work/reference.png" })), None);

    for (name, args) in [
        ("run_command", json!({ "CommandLine": "ls" })),
        ("search_web", json!({ "query": "x" })),
        ("read_url_content", json!({ "Url": "https://example.com" })),
        ("write_file", json!({ "Path": "result.png" })),
        ("browser_subagent", json!({})),
        ("mcp_tool", json!({ "ServerName": "cpt" })),
        ("invoke_subagent", json!({ "TypeName": "self" })),
        ("invoke_subagent", json!({ "TypeName": "research" })),
        ("read_file", json!({ "Path": "../secret.txt" })),
        ("read_file", json!({ "Path": "/etc/passwd" })),
        ("read_file", json!({ "Path": "/other/prompt.txt" })),
        ("read_file", json!({ "Path": "sub/prompt.txt" })),
    ] {
        assert!(call(name, args).is_some(), "{name} should be refused");
    }
    assert!(Agy.check_media_tool(&json!({})).is_some());
}
