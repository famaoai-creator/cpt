//! Models, efforts, what sessions used and what it costs at list price.
use cpt::adapter::{self, Usage};
use cpt::prices::{Mode, Prices, Tokens};
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

/// A managed tree with company-b allowing `allow`, cpt's state and config beside it.
struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

impl T {
    fn new(allow: &str, connections: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (root, state, config) = (base.join("work"), base.join("state"), base.join("config"));
        for (p, text) in [
            (root.join(cpt::ROOT_FILE), String::new()),
            (root.join("b/.label.toml"), format!("compartment = \"company-b\"\nallow = [{allow}]\n")),
            (config.join("connections.toml"), connections.to_owned()),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fs::create_dir_all(&state).unwrap();
        T { _tmp: tmp, root, state, config }
    }

    fn cpt(&self, args: &[&str]) -> (bool, String, String) {
        let out = tree::cpt()
            .args(args)
            .current_dir(self.root.join("b"))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn plan(&self, args: &[&str]) -> serde_json::Value {
        let mut a = vec!["run", "--print"];
        a.extend_from_slice(args);
        let (ok, out, err) = self.cpt(&a);
        assert!(ok, "{err}");
        serde_json::from_str(&out).unwrap()
    }
}

const CONTRACTS: &str =
    "[b-sonnet]\nkind = \"llm\"\nmodel = \"claude-sonnet-5-5\"\nmodels = [\"claude-sonnet-5-5\", \"claude-haiku-5-5\"]\neffort = \"medium\"\n\
                         [b-gpt]\nkind = \"llm\"\nagent = \"codex\"\nmodel = \"gpt-6-sol\"\n";

#[test]
fn a_model_and_an_effort_reach_each_agent_in_its_own_terms() {
    let t = T::new("\"b-sonnet\", \"b-gpt\", \"devin\"", CONTRACTS);
    // Claude Code: the contract's default, on its command line.
    let p = t.plan(&["--llm", "b-sonnet"]);
    let args: Vec<String> = serde_json::from_value(p["args"].clone()).unwrap();
    assert!(args.windows(2).any(|w| w == ["--model", "claude-sonnet-5-5"]), "{args:?}");
    assert!(args.windows(2).any(|w| w == ["--effort", "medium"]), "{args:?}");
    // The notes cpt run prints come with the plan too.
    assert!(p["notes"].as_array().is_some_and(|n| n.iter().any(|l| l.as_str().is_some_and(|l| l.starts_with("llm:")))), "{}", p["notes"]);
    // The person picks another the contract allows; not one it does not.
    let p = t.plan(&["--llm", "b-sonnet", "--model", "claude-haiku-5-5", "--effort", "max"]);
    assert_eq!((p["model"].as_str(), p["effort"].as_str()), (Some("claude-haiku-5-5"), Some("max")));
    let (ok, _, err) = t.cpt(&["run", "--print", "--llm", "b-sonnet", "--model", "claude-opus-5-5"]);
    assert!(!ok && err.contains("not one this LLM may use"), "{err}");
    let (ok, _, err) = t.cpt(&["run", "--print", "--llm", "b-sonnet", "--effort", "ultra"]);
    assert!(!ok && err.contains("low, medium, high, xhigh, max"), "{err}");
    // Codex: in its config.toml.
    let p = t.plan(&["--llm", "b-gpt", "--effort", "xhigh"]);
    let config =
        p["files"].as_array().unwrap().iter().find(|f| f["path"].as_str().unwrap().ends_with("config.toml")).unwrap()["text"].as_str().unwrap().to_owned();
    let c: toml::Table = toml::from_str(&config).unwrap();
    assert_eq!((c["model"].as_str(), c["model_reasoning_effort"].as_str()), (Some("gpt-6-sol"), Some("xhigh")));
    assert_eq!(c["default_permissions"].as_str(), Some("cpt"), "cpt's rules stay");
    // Devin: a model, and no effort.
    let p = t.plan(&["--llm", "devin", "--model", "swe-2-high"]);
    assert!(p["args"].to_string().contains("\"--model\",\"swe-2-high\""));
    let (ok, _, err) = t.cpt(&["run", "--print", "--llm", "devin", "--effort", "high"]);
    assert!(!ok && err.contains("takes no effort"), "{err}");
    let (ok, _, err) = t.cpt(&["run", "--print", "--llm", "devin", "--model", "--bare"]);
    assert!(!ok && err.contains("no model name"), "{err}");
}

#[test]
fn arguments_that_would_leave_the_rules_are_refused_for_every_agent() {
    let t = T::new("\"claude\", \"codex\", \"devin\"", "");
    for (llm, arg) in [
        ("claude", "--settings"),
        ("claude", "--bare"),
        ("claude", "--dangerously-skip-permissions"),
        ("claude", "--add-dir=/"),
        ("claude", "--model"),
        ("codex", "-c"),
        ("codex", "-csandbox_mode=\"danger-full-access\""),
        ("codex", "--config=default_permissions=x"),
        ("codex", "--dangerously-bypass-approvals-and-sandbox"),
        ("codex", "--disable"),
        ("codex", "-m"),
        ("devin", "--model"),
    ] {
        let (ok, _, err) = t.cpt(&["run", "--print", "--llm", llm, "--", arg, "x"]);
        assert!(!ok && err.contains("is not run as a compartment"), "{llm} {arg}: {err}");
    }
    for (llm, sub) in [("claude", "mcp"), ("codex", "sandbox"), ("codex", "cloud"), ("codex", "apply")] {
        let (ok, _, err) = t.cpt(&["run", "--print", "--llm", llm, "--", sub]);
        assert!(!ok && err.contains("is not run as a compartment"), "{llm} {sub}: {err}");
    }
    // What leaves nothing still goes through, and a prompt after `--` is the agent's.
    for (llm, args) in [("claude", vec!["-c"]), ("codex", vec!["exec", "--skip-git-repo-check", "hi"]), ("claude", vec!["-p", "--", "--settings"])] {
        let mut a = vec!["run", "--print", "--llm", llm, "--"];
        a.extend(args.iter().copied());
        let (ok, _, err) = t.cpt(&a);
        assert!(ok, "{llm} {args:?}: {err}");
    }
}

#[test]
fn claude_settings_keep_hooks_and_permission_checks_on() {
    let t = T::new("\"claude\"", "");
    let p = t.plan(&[]);
    assert_eq!(p["settings"]["disableAllHooks"], false);
    assert_eq!(p["settings"]["permissions"]["disableBypassPermissionsMode"], "disable");
}

#[test]
fn claude_settings_keep_the_accounts_skills_and_plugins_out_of_the_compartment() {
    let t = T::new("\"claude\"", "");
    let p = t.plan(&[]);
    assert_eq!(p["settings"]["syncClaudeAiSkills"], false);
    assert_eq!(p["settings"]["syncClaudeAiPlugins"], false);
    let reserved = cpt::adapter::Adapter::describe(&cpt::adapter::builtin::claude::Claude).reserved_settings;
    for k in ["syncClaudeAiSkills", "syncClaudeAiPlugins"] {
        assert!(reserved.iter().any(|r| r == k), "{k}");
    }
}

// ---- prices ------------------------------------------------------------------------------

const PRICES: &str = r#"{ "version": "1.0.0", "currency": "USD", "unit": "per_1k_tokens",
  "models": {
    "claude-opus-5-5": { "prompt": 0.004, "completion": 0.02, "cache_read": 0.0002, "cache_write": 0.005, "cache_write_1h": 0.008 },
    "claude-sonnet-5-5": { "prompt": 0.002, "completion": 0.01 },
    "claude-haiku-5-5": { "prompt": 0.0001, "completion": 0.0005, "cache_read": 0.00001, "cache_write": 0.000125 },
    "claude-fable-5-2": { "prompt": 0.008, "completion": 0.04 },
    "gpt-6-sol": { "prompt": 0.002, "completion": 0.01, "cache_read": 0.0002 },
    "gpt-6-luna": { "prompt": 0.0001, "completion": 0.0005 },
    "grok-4.7": { "prompt": 0.002, "completion": 0.006, "tiers": [{ "input_tokens_above": 200000, "prompt": 0.004, "completion": 0.012 }] }
  },
  "aliases": { "opus": "claude-opus-5-5" },
  "default": { "prompt": 0, "completion": 0 } }"#;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn models_are_found_as_kyberion_finds_them() {
    let p = Prices::parse(PRICES).unwrap();
    assert_eq!(p.find("claude-opus-5-5"), Some("claude-opus-5-5"));
    assert_eq!(p.find("opus"), Some("claude-opus-5-5"));
    assert_eq!(p.find("claude-opus-5-5-20261101"), Some("claude-opus-5-5"));
    assert_eq!(p.find("Claude Opus 5.5"), Some("claude-opus-5-5"));
    assert_eq!(p.find("swe-2-high"), None, "no price is no price");
}

#[test]
fn every_token_is_priced_by_its_kind() {
    let p = Prices::parse(PRICES).unwrap();
    let call = Mode { per_call: true, ..Mode::default() };
    // The file's own rates: 1M of each kind.
    let m = 1_000_000;
    let t = Tokens { input: m, output: m, cache_read: m, cache_write: m, cache_write_1h: m, web_searches: 0 };
    let x = p.cost("claude-opus-5-5", &t, call).unwrap();
    assert!(close(x.cost, 4.0 + 20.0 + 0.2 + 5.0 + 8.0) && x.derived.is_empty(), "{x:?}");
    // Rates the file lacks follow Anthropic's published multipliers, and say so.
    let x = p.cost("claude-sonnet-5-5", &t, call).unwrap();
    assert!(close(x.cost, 2.0 + 10.0 + 0.10 + 2.5 + 4.0), "Sonnet 5.5 reads at 0.05x: {x:?}");
    assert_eq!(x.derived.len(), 3);
    let x = p.cost("claude-fable-5-2", &Tokens { cache_read: m, ..Tokens::default() }, call).unwrap();
    assert!(close(x.cost, 0.20), "Fable 5.2 reads at 0.025x: {x:?}");
    // Fast mode doubles everything; US-only inference adds a tenth; web search is apart.
    let x = p.cost("claude-opus-5-5", &Tokens { input: m, output: m, ..Tokens::default() }, Mode { speed: Some("fast"), ..call }).unwrap();
    assert!(close(x.cost, 8.0 + 40.0), "{x:?}");
    let x = p.cost("claude-opus-5-5", &Tokens { input: m, web_searches: 1000, ..Tokens::default() }, Mode { geo: Some("us"), ..call }).unwrap();
    assert!(close(x.cost, 4.4 + 10.0), "{x:?}");
    // Haiku 5.5 over 100,000 input tokens: five times, for that call alone.
    let long = Tokens { input: 1000, cache_read: 100_000, output: 1000, ..Tokens::default() };
    let x = p.cost("claude-haiku-5-5", &long, call).unwrap();
    assert!(close(x.cost, (1000.0 * 0.0005 + 100_000.0 * 0.00005 + 1000.0 * 0.0025) / 1000.0), "{x:?}");
    let x = p.cost("claude-haiku-5-5", &Tokens { input: 1000, output: 1000, ..Tokens::default() }, call).unwrap();
    assert!(close(x.cost, (1000.0 * 0.0001 + 1000.0 * 0.0005) / 1000.0), "{x:?}");
    // A long-context tier from the file.
    let x = p.cost("grok-4.7", &Tokens { input: 200_000, ..Tokens::default() }, call).unwrap();
    assert!(close(x.cost, 0.8), "{x:?}");
    // Codex's cache writes cost what input costs, unless the file says more.
    let x = p.cost("gpt-6-sol", &Tokens { input: m, cache_read: m, cache_write: m, ..Tokens::default() }, call).unwrap();
    assert!(close(x.cost, 2.0 + 0.2 + 2.0), "{x:?}");
    // A cache read without a rate, or an unknown model: no price rather than a guess.
    assert!(p.cost("gpt-6-luna", &Tokens { cache_read: 1, ..Tokens::default() }, call).is_none());
    assert!(p.cost("gpt-6-luna", &Tokens { input: 1, ..Tokens::default() }, call).is_some());
    assert!(p.cost("swe-2-high", &Tokens { input: 1, ..Tokens::default() }, call).is_none());
}

// ---- usage -------------------------------------------------------------------------------

fn write(p: &Path, lines: &[serde_json::Value]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
}

#[allow(clippy::too_many_arguments)]
fn claude_line(session: &str, msg: &str, time: &str, input: u64, out: u64, read: u64, w5: u64, w1h: u64, speed: &str) -> serde_json::Value {
    json!({ "type": "assistant", "sessionId": session, "timestamp": time, "requestId": format!("req-{msg}"),
            "message": { "id": msg, "model": "claude-opus-5-5", "usage": {
                "input_tokens": input, "output_tokens": out, "cache_read_input_tokens": read,
                "cache_creation_input_tokens": w5 + w1h,
                "cache_creation": { "ephemeral_5m_input_tokens": w5, "ephemeral_1h_input_tokens": w1h },
                "speed": speed, "inference_geo": "global", "server_tool_use": { "web_search_requests": 0 } } } })
}

#[test]
fn claude_transcripts_give_each_call_once() {
    let home = tempfile::tempdir().unwrap();
    let f = home.path().join("projects/-w-b/s1.jsonl");
    write(
        &f,
        &[
            json!({ "type": "user", "sessionId": "s1", "timestamp": "2026-12-05T10:00:00Z", "message": { "role": "user", "content": "hi" } }),
            // One message in two parts: the same usage twice.
            claude_line("s1", "m1", "2026-12-05T10:00:01Z", 2, 100, 1000, 0, 5000, "standard"),
            claude_line("s1", "m1", "2026-12-05T10:00:02Z", 2, 150, 1000, 0, 5000, "standard"),
            claude_line("s1", "m2", "2026-12-05T10:00:03Z", 3, 50, 6000, 10, 0, "fast"),
            // Another conversation, and a call before the launch.
            claude_line("s2", "m3", "2026-12-05T10:00:04Z", 9, 9, 9, 0, 0, "standard"),
            claude_line("s1", "m0", "2026-12-05T09:00:00Z", 7, 7, 7, 0, 0, "standard"),
        ],
    );
    let a = adapter::for_agent(cpt::connect::Agent::Builtin("claude")).unwrap();
    let start = cpt_adapter::unix_of_rfc3339("2026-12-05T10:00:00Z").unwrap();
    let convs: BTreeSet<String> = ["s1".to_owned()].into();
    let mut u = cpt::usage::collect(a, home.path(), start, start + 60, &convs).unwrap();
    u.sort_by(|x, y| x.id.cmp(&y.id));
    assert_eq!(u.len(), 2, "{u:?}");
    assert_eq!((u[0].output, u[0].cache_write_1h, u[0].cache_write), (150, 5000, 0), "the last part of m1");
    assert_eq!(u[1].speed.as_deref(), Some("fast"));
    let p = Prices::parse(PRICES).unwrap();
    let v = cpt::usage::by_model(&u, Some(&p));
    let rows = v.as_array().unwrap();
    assert_eq!(rows.len(), 2, "standard and fast apart: {v}");
    let standard = (2.0 * 0.004 + 150.0 * 0.02 + 1000.0 * 0.0002 + 5000.0 * 0.008) / 1000.0;
    let fast = 2.0 * (3.0 * 0.004 + 50.0 * 0.02 + 6000.0 * 0.0002 + 10.0 * 0.005) / 1000.0;
    let total: f64 = rows.iter().map(|r| r["cost"].as_f64().unwrap()).sum();
    assert!(close(total, standard + fast), "{v}");
    // Without the conversations, the time alone decides.
    assert_eq!(cpt::usage::collect(a, home.path(), start, start + 60, &BTreeSet::new()).unwrap().len(), 3);
}

#[test]
fn codex_rollouts_give_each_call_once() {
    let home = tempfile::tempdir().unwrap();
    let id = "01a24604-6086-7900-b453-232d92e148c0";
    let tc = |time: &str, total: u64, input: u64, cached: u64, out: u64| {
        json!({ "timestamp": time, "type": "event_msg", "payload": { "type": "token_count", "info": {
            "total_token_usage": { "input_tokens": total, "cached_input_tokens": 0, "output_tokens": 0, "total_tokens": total },
            "last_token_usage": { "input_tokens": input, "cached_input_tokens": cached, "cache_write_input_tokens": 0, "output_tokens": out, "total_tokens": input + out } } } })
    };
    write(
        &home.path().join(format!("sessions/2026/12/05/rollout-2026-12-05T10-00-00-{id}.jsonl")),
        &[
            json!({ "timestamp": "2026-12-05T10:00:00Z", "type": "session_meta", "payload": { "id": id } }),
            json!({ "timestamp": "2026-12-05T10:00:00Z", "type": "turn_context", "payload": { "model": "gpt-6-sol" } }),
            tc("2026-12-05T10:00:01Z", 1000, 1000, 800, 20),
            tc("2026-12-05T10:00:01Z", 1000, 1000, 800, 20),
            tc("2026-12-05T10:00:02Z", 2500, 1500, 1200, 30),
        ],
    );
    let a = adapter::for_agent(cpt::connect::Agent::Builtin("codex")).unwrap();
    let start = cpt_adapter::unix_of_rfc3339("2026-12-05T10:00:00Z").unwrap();
    let u = cpt::usage::collect(a, home.path(), start, start + 60, &BTreeSet::new()).unwrap();
    assert_eq!(u.len(), 2, "the repeated event is one call: {u:?}");
    let sum = u.iter().fold(Usage::default(), |mut s, x| {
        s.input += x.input;
        s.cache_read += x.cache_read;
        s.output += x.output;
        s
    });
    assert_eq!((sum.input, sum.cache_read, sum.output), (500, 2000, 50));
    assert_eq!(u[0].conversation.as_deref(), Some(id));
    assert_eq!(u[0].model.as_deref(), Some("gpt-6-sol"));
}

#[test]
fn devin_answers_carry_their_metrics() {
    let a = adapter::for_agent(cpt::connect::Agent::Builtin("devin")).unwrap();
    let row = json!({ "conversation": "spiny-dirigible", "id": "m1", "time": 1_796_474_174_i64, "model": "swe-2-high",
                      "metrics": { "input_tokens": 137, "output_tokens": 117, "cache_read_tokens": 12160, "cache_creation_tokens": null } });
    let u = a.usage(0, "data/devin/cli/sessions.db", &[row.to_string()]).unwrap();
    assert_eq!((u[0].input, u[0].output, u[0].cache_read, u[0].cache_write), (137, 117, 12160, 0));
    let d = a.describe();
    assert!(d.usage[0].sqlite.as_deref().unwrap().starts_with("select"));
}

#[test]
fn a_launch_is_settled_once_and_summed_by_compartment_and_model() {
    let t = T::new("\"claude\"", "");
    fs::write(t.config.join(cpt::prices::PRICES_FILE), PRICES).unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let home = t.state.join("agents/company-b");
    let now = cpt::clock::now_unix();
    let at = |d: i64| cpt::clock::rfc3339(now + d);
    write(&home.join("projects/-w-b/s1.jsonl"), &[claude_line("s1", "m1", &at(1), 1000, 1000, 0, 0, 0, "standard")]);
    let mut more = serde_json::Map::new();
    more.insert("role".into(), json!("reviewer"));
    more.insert("ref".into(), json!("work:company-b/w7:review"));
    more.insert("agent_home".into(), json!(home));
    cpt::life::start_with(&t.root, &b, "r1", "claude", 1, more).unwrap();
    cpt::life::end(&t.root, "r1", "other").unwrap();
    // The record ends after the call: let the end be later than it.
    std::thread::sleep(std::time::Duration::from_millis(10));
    let settled = cpt::usage::settle(&t.root, &t.config, &t.state, None).unwrap();
    assert_eq!(settled, ["r1"]);
    let budget = t.config.join(cpt::budget::BUDGETS_FILE);
    fs::write(&budget, "[company-b]\nwork_tokens = 2000\n").unwrap();
    assert!(cpt::budget::check_work(&t.root, &t.config, "company-b", Some("work:company-b/w8"), &adapter::by_name("claude").unwrap().describe()).is_ok());
    let no_usage = adapter::by_name("cursor").unwrap().describe();
    let denied = cpt::budget::check_work(&t.root, &t.config, "company-b", Some("work:company-b/w8"), &no_usage).unwrap_err();
    assert!(denied.message.contains("cannot report usage"));
    let out = tree::cpt()
        .args(["run", "--ref", "work:company-b/w7"])
        .current_dir(t.root.join("b"))
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_CLAUDE", "/usr/bin/true")
        .output()
        .unwrap();
    let (ok, err) = (out.status.success(), String::from_utf8_lossy(&out.stderr));
    assert!(!ok && err.contains("work_tokens=2000"), "{err}");
    fs::remove_file(&budget).unwrap();
    assert!(cpt::usage::settle(&t.root, &t.config, &t.state, None).unwrap().is_empty(), "once");
    assert!(cpt::audit::verify(&t.root).is_ok());
    let rows = cpt::usage::report(&t.root, cpt::prices::load(&t.config).unwrap().as_ref(), &["compartment", "model"], None, None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].key["compartment"].as_str(), rows[0].key["model"].as_str(), rows[0].launches), ("company-b", "claude-opus-5-5", 1));
    assert!(close(rows[0].cost.unwrap(), (1000.0 * 0.004 + 1000.0 * 0.02) / 1000.0));
    // And from the command line, which a session may not run.
    let (ok, out, err) = t.cpt(&["cost", "--by", "llm,role,work"]);
    assert!(out.contains("company-b/w7") && out.contains("reviewer"), "{out} {err}");
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(close(v["total"]["cost"].as_f64().unwrap(), 0.024), "{v}");
    let out = tree::cpt().args(["cost"]).current_dir(t.root.join("b")).env("CPT_SESSION", "company-b").output().unwrap();
    assert!(!out.status.success());
}

#[test]
fn a_url_setting_on_this_machine_makes_calls_free_only_for_the_agent_that_calls_that_url() {
    // Claude Code calls its own API whatever `url` says: its calls are priced.
    let t = T::new("\"b-claude\"", "[b-claude]\nkind = \"llm\"\nmodel = \"claude-opus-5-5\"\nsettings = { url = \"http://localhost:9\" }\n");
    fs::write(t.config.join(cpt::prices::PRICES_FILE), PRICES).unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let home = t.state.join("agents/company-b");
    let now = cpt::clock::now_unix();
    write(&home.join("projects/-w-b/s1.jsonl"), &[claude_line("s1", "m1", &cpt::clock::rfc3339(now + 1), 1000, 1000, 0, 0, 0, "standard")]);
    let mut more = serde_json::Map::new();
    more.insert("agent_home".into(), json!(home));
    cpt::life::start_with(&t.root, &b, "r1", "b-claude", 1, more).unwrap();
    cpt::life::end(&t.root, "r1", "other").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(10));
    assert_eq!(cpt::usage::settle(&t.root, &t.config, &t.state, None).unwrap(), ["r1"]);
    let rows = cpt::usage::report(&t.root, cpt::prices::load(&t.config).unwrap().as_ref(), &["compartment"], None, None).unwrap();
    assert!(close(rows[0].cost.unwrap(), 0.024), "{:?}", rows[0].cost);
}

#[test]
fn a_database_whose_new_rows_sit_in_its_wal_is_read() {
    // Devin's database in WAL mode: the main file keeps an old time, its `-wal` the new one.
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("data/devin/cli");
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("sessions.db");
    {
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("create table message_nodes (session_id text, chat_message text, created_at integer)").unwrap();
        let msg = json!({ "message_id": "m1", "metadata": { "generation_model": "swe-2-high", "metrics": { "input_tokens": 5, "output_tokens": 7 } } });
        c.execute("insert into message_nodes values ('c1', ?1, ?2)", rusqlite::params![msg.to_string(), cpt::clock::now_unix()]).unwrap();
    }
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    fs::File::options().write(true).open(&db).unwrap().set_modified(old).unwrap();
    fs::write(dir.join("sessions.db-wal"), "").unwrap();
    let a = adapter::for_agent(cpt::connect::Agent::Builtin("devin")).unwrap();
    let now = cpt::clock::now_unix();
    let u = cpt::usage::collect(a, home.path(), now - 10, now + 10, &BTreeSet::new()).unwrap();
    assert_eq!(u.iter().map(|x| (x.input, x.output)).collect::<Vec<_>>(), [(5, 7)]);
}

/// A cost goes into the audit log as a float; the log must verify after it (a float that
/// does not read back as written would break the chain).
#[test]
fn a_cost_in_the_log_reads_back_as_written() {
    for x in [0.14818759999999997_f64, 0.1 + 0.2, 1e-7 * 3.0, 0.025024000000000005] {
        let s = serde_json::json!({ "cost": x }).to_string();
        let back: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back.to_string(), s, "{x}");
    }
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join(cpt::ROOT_FILE), "").unwrap();
    for x in [0.14818759999999997_f64, 0.025024000000000005, 0.1 + 0.2] {
        cpt::audit::append(tmp.path(), &serde_json::json!({ "access": "usage", "cost": x })).unwrap();
    }
    cpt::audit::verify(tmp.path()).unwrap();
}

#[test]
fn a_compartment_that_spent_its_budget_starts_nothing_this_month() {
    let t = T::new("\"claude\"", "");
    fs::write(t.config.join(cpt::prices::PRICES_FILE), PRICES).unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::life::start(&t.root, &b, "r1", "claude", 1).unwrap();
    cpt::life::end(&t.root, "r1", "other").unwrap();
    cpt::audit::append(
        &t.root,
        &json!({ "tool": "cpt run", "access": "usage", "event": "usage", "compartment": "company-b", "run": "r1", "llm": "claude",
        "models": [{ "model": "claude-opus-5-5", "tokens": Tokens { input: 1000, output: 1000, ..Default::default() }, "cost": 30.0 },
                   { "model": "unlisted", "tokens": Tokens { input: 17, ..Default::default() }, "cost": null }] }),
    )
    .unwrap();
    let today = cpt::clock::date(cpt::clock::now_unix());

    // No budget: nothing to say.
    assert!(cpt::budget::standing(&t.root, &t.config, "company-b", &today).unwrap().is_none());
    fs::write(t.config.join(cpt::budget::BUDGETS_FILE), "[company-b]\nmonthly = 50.0\n").unwrap();
    let s = cpt::budget::standing(&t.root, &t.config, "company-b", &today).unwrap().unwrap();
    assert!(close(s.spent, 30.0) && close(s.left, 20.0), "{s:?}");
    assert_eq!(s.unpriced, ["unlisted"]);
    for by in ["compartment", "model"] {
        let (ok, out, err) = t.cpt(&["cost", "--by", by]);
        assert!(ok, "{err}");
        let report: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["total"]["cost"], 30.0);
        assert_eq!(report["total"]["complete"], false);
        assert_eq!(report["total"]["unpriced"], json!(["unlisted"]));
        assert_eq!(report["total"]["tokens"]["input"], 1017);
        if by == "compartment" {
            assert!(report["rows"][0]["cost"].is_null());
            assert_eq!(report["rows"][0]["priced_subtotal"], 30.0);
        }
    }
    // Last month's spending is last month's.
    let next_month = if &today[5..7] == "12" {
        format!("{}-01-15", today[..4].parse::<u32>().unwrap() + 1)
    } else {
        format!("{}-{:02}-15", &today[..4], today[5..7].parse::<u32>().unwrap() + 1)
    };
    assert!(close(cpt::budget::standing(&t.root, &t.config, "company-b", &next_month).unwrap().unwrap().spent, 0.0));

    fs::write(t.config.join(cpt::budget::BUDGETS_FILE), "[company-b]\nmonthly = 25.0\n").unwrap();
    let run = || {
        tree::cpt()
            .args(["run"])
            .current_dir(t.root.join("b"))
            .env("CPT_STATE_DIR", &t.state)
            .env("CPT_CONFIG_DIR", &t.config)
            .env("CPT_CLAUDE", "/usr/bin/true")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let out = run();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("unlisted") && err.contains("model-prices.json"), "{err}");
    let mut prices: serde_json::Value = serde_json::from_str(PRICES).unwrap();
    prices["models"]["unlisted"] = json!({"prompt":0,"completion":0});
    fs::write(t.config.join(cpt::prices::PRICES_FILE), prices.to_string()).unwrap();
    let out = run();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("has spent its budget"), "{err}");
    let (ok, out, err) = t.cpt(&["cost"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(close(v["budgets"][0]["left"].as_f64().unwrap(), -5.0), "{v}");

    // A budget without a price list cannot be kept: refused, not guessed.
    fs::remove_file(t.config.join(cpt::prices::PRICES_FILE)).unwrap();
    assert!(cpt::budget::standing(&t.root, &t.config, "company-b", &today).unwrap_err().message.contains("no price list"));
    assert!(cpt::budget::load(&t.config).is_ok());
    fs::write(t.config.join(cpt::budget::BUDGETS_FILE), "[company-b]\nmonthly = -1\n").unwrap();
    assert!(cpt::budget::load(&t.config).is_err());
}

#[test]
fn role_defaults_respect_the_contract_and_explicit_launch_choices() {
    let t = T::new("\"b-sonnet\"", CONTRACTS);
    let set = |model: &str| {
        fs::write(
            t.root.join("b/.label.toml"),
            format!(
                r#"compartment="company-b"
allow=["b-sonnet"]
[role.check]
model="{model}"
effort="low"
shell=false
subagents=false
"#
            ),
        )
        .unwrap()
    };
    set("claude-haiku-5-5");
    let p = t.plan(&["--role", "check"]);
    assert_eq!(p["model"], "claude-haiku-5-5");
    assert_eq!(p["effort"], "low");
    let deny = p["settings"]["permissions"]["deny"].as_array().unwrap();
    for name in ["Agent", "Bash"] {
        assert!(deny.iter().any(|v| v == name));
    }
    let p = t.plan(&["--role", "check", "--model", "claude-sonnet-5-5", "--effort", "high"]);
    assert_eq!(p["model"], "claude-sonnet-5-5");
    assert_eq!(p["effort"], "high");
    set("unknown");
    let (ok, _, err) = t.cpt(&["run", "--print", "--role", "check"]);
    assert!(!ok && err.contains("not one this LLM may use"), "{err}");
}

#[test]
fn a_factory_role_is_portable_across_the_builtin_agents() {
    let kit: toml::Table = toml::from_str(include_str!("../kits/software-factory/kit.toml")).unwrap();
    let label = kit["request"]["label"].as_str().unwrap().replace("filled-by-cpt-kit-status", &"0".repeat(64));
    for name in adapter::builtin_names() {
        let settings = if *name == "api" { "settings={protocol='openai',url='http://localhost:9999/v1'}" } else { "" };
        let mapping = if *name == "claude" { String::new() } else { format!("tiers={{balanced='{name}-test'}}") };
        let t = T::new("", &format!("[factory-llm]\nkind='llm'\nagent='{name}'\n{mapping}\n{settings}\n[dev]\nkind='connector'\ncommand='true'\n"));
        fs::write(t.root.join("b/.label.toml"), format!("compartment='company-b'\n{label}")).unwrap();
        for role in ["implementer", "implementer-check"] {
            let p = t.plan(&["--role", role]);
            assert_eq!(p["llm"], "factory-llm");
            if *name == "claude" {
                assert!(p["model"].as_str().unwrap().contains("sonnet"));
            } else {
                assert_eq!(p["model"], format!("{name}-test"));
            }
            if matches!(*name, "api" | "devin" | "cursor") {
                assert!(p["effort"].is_null(), "{name}");
            } else {
                assert_eq!(p["effort"], "medium", "{name}");
            }
            if *name == "codex" {
                let f = p["files"].as_array().unwrap().iter().find(|f| f["path"].as_str().unwrap().ends_with("config.toml")).unwrap();
                let conf: toml::Table = toml::from_str(f["text"].as_str().unwrap()).unwrap();
                for feature in ["multi_agent", "multi_agent_v2", "shell_tool"] {
                    assert_eq!(conf["features"][feature].as_bool(), Some(false));
                }
            }
        }
    }
}

#[test]
fn codex_roles_can_use_the_builtin_catalogue() {
    let t = T::new("\"b-gpt\"", "[b-gpt]\nkind='llm'\nagent='codex'\n");
    for (tier, model) in [("deep", "gpt-6.3-astra"), ("balanced", "gpt-6.2-sol"), ("fast", "gpt-6-luna")] {
        fs::write(t.root.join("b/.label.toml"), format!("compartment='company-b'\nallow=['b-gpt']\n[role.worker]\nmodel_tier='{tier}'\n")).unwrap();
        assert_eq!(t.plan(&["--role", "worker"])["model"], model);
    }
}

#[test]
fn agy_roles_can_use_the_builtin_catalogue() {
    let t = T::new("\"b-agy\"", "[b-agy]\nkind='llm'\nagent='agy'\n");
    for (tier, model) in [("deep", "gemini-4-carbon"), ("balanced", "gemini-4-neon"), ("fast", "gemini-helium")] {
        fs::write(t.root.join("b/.label.toml"), format!("compartment='company-b'\nallow=['b-agy']\n[role.worker]\nmodel_tier='{tier}'\n")).unwrap();
        assert_eq!(t.plan(&["--role", "worker"])["model"], model);
    }
}

#[test]
fn agy_suffixed_model_ids_resolve_tiers_and_windows_within_their_agent() {
    let t = T::new("\"b-agy\"", "[b-agy]\nkind='llm'\nagent='agy'\nmodels=['gemini-4-neon-high','gemini-helium-high']\n");
    for (tier, model) in [("balanced", "gemini-4-neon-high"), ("fast", "gemini-helium-high")] {
        fs::write(t.root.join("b/.label.toml"), format!("compartment='company-b'\nallow=['b-agy']\n[role.worker]\nmodel_tier='{tier}'\nmin_context=500000\n"))
            .unwrap();
        assert_eq!(t.plan(&["--role", "worker"])["model"], model);
    }
    let open = T::new("\"b-agy\"", "[b-agy]\nkind='llm'\nagent='agy'\n");
    fs::write(open.root.join("b/.label.toml"), "compartment='company-b'\nallow=['b-agy']\n[role.worker]\nmin_context=500000\n").unwrap();
    for slug in ["gemini-helium-high", "claude-opus-5-5-high"] {
        assert_eq!(open.plan(&["--role", "worker", "--model", slug])["model"], slug);
    }
    let other = T::new("\"b-gpt\"", "[b-gpt]\nkind='llm'\nagent='codex'\n");
    fs::write(other.root.join("b/.label.toml"), "compartment='company-b'\nallow=['b-gpt']\n[role.worker]\nmin_context=500000\n").unwrap();
    let (ok, _, err) = other.cpt(&["run", "--print", "--role", "worker", "--model", "gemini-helium-high"]);
    assert!(!ok && err.contains("500000"), "{err}");
}

#[test]
fn a_tier_respects_the_agent_and_model_list_and_requires_a_known_minimum_window() {
    let t = T::new("\"b-gpt\"", "[b-gpt]\nkind='llm'\nagent='codex'\nmodels=['tiny','usable']\n");
    // Claude: the newest model of the tier comes first in the adapter's table.
    let table = adapter::by_name("claude").unwrap().describe().model_limits;
    for (tier, model) in [("deep", "claude-fable-5-2"), ("balanced", "claude-sonnet-5-6"), ("fast", "claude-haiku-5-5")] {
        assert_eq!(table.iter().find(|m| m.tier.as_deref() == Some(tier)).unwrap().model, model);
    }
    fs::write(t.root.join("b/.label.toml"), "compartment='company-b'\nallow=['b-gpt']\n[role.worker]\nmodel_tier='fast'\nmin_context=8000\n").unwrap();
    fs::write(t.config.join("models.toml"),"[model.tiny]\nagent='codex'\ntier='fast'\ncontext=1024\n[model.usable]\nagent='codex'\ntier='fast'\ncontext=8192\n[model.extra]\nagent='codex'\ntier='fast'\ncontext=10000\n").unwrap();
    assert_eq!(t.plan(&["--role", "worker"])["model"], "usable");
    let (ok, _, err) = t.cpt(&["run", "--print", "--role", "worker", "--model", "tiny"]);
    assert!(!ok && err.contains("8000"), "{err}");
    let t = T::new("\"b-gpt\"", "[b-gpt]\nkind='llm'\nagent='codex'\nmodels=['only','test-*']\n");
    fs::write(t.root.join("b/.label.toml"), "compartment='company-b'\nallow=['b-gpt']\n[role.worker]\nmodel_tier='balanced'\n").unwrap();
    fs::write(t.config.join("models.toml"), "[model.only]\nagent='devin'\ntier='balanced'\n[model.'test-*']\nagent='codex'\ntier='balanced'\n").unwrap();
    let (ok, _, err) = t.cpt(&["run", "--print", "--role", "worker"]);
    assert!(!ok && err.contains("tiers.balanced"), "{err}");
    for extra in ["tiers={fast='x'}\nmodels=['y']", "tiers={typo='x'}"] {
        assert!(cpt::connect::Connections::parse(&format!("[demo]\nkind='llm'\n{extra}")).is_err());
    }
    for role in ["model_tier='cheap'", "min_context=0", "model='m'\nmodel_tier='fast'", "reasoning='low'\neffort='high'"] {
        assert!(cpt::label::Label::parse(&format!("compartment='demo'\n[role.worker]\n{role}")).is_err());
    }
}

#[test]
fn invalid_rates_identify_the_model_and_field() {
    for (extra, field) in [(r#""cache_read":-1"#, "cache_read"), (r#""tiers":[{"input_tokens_above":1,"prompt":0,"completion":-1}]"#, "tiers[0].completion")] {
        let text = format!(r#"{{"models":{{"demo":{{"prompt":0,"completion":0,{extra}}}}}}}"#);
        let err = Prices::parse(&text).unwrap_err();
        assert!(err.contains("demo") && err.contains(field) && err.contains("0 or more"), "{err}");
    }
}

#[test]
fn cost_rejects_impossible_and_reversed_dates() {
    let t = T::new("\"claude\"", "");
    for args in [vec!["cost", "--since", "2026-02-29"], vec!["cost", "--since", "2026-03-02", "--until", "2026-03-01"]] {
        let (ok, _, err) = t.cpt(&args);
        assert!(!ok && (err.contains("YYYY-MM-DD") || err.contains("on or before")), "{err}");
    }
}

#[test]
fn a_missing_cache_rate_does_not_erase_priced_calls_of_the_same_model() {
    let call = Usage { model: Some("gpt-6-luna".into()), input: 1000, ..Default::default() };
    let cached = Usage { cache_read: 10, ..call.clone() };
    let rows = cpt::usage::by_model(&[cached, call], Some(&Prices::parse(PRICES).unwrap()));
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["cost"], 0.0001);
    assert!(rows[1]["cost"].is_null());
    assert_eq!(rows[1]["tokens"]["cache_read"], 10);
}

#[test]
fn missing_counts_cannot_be_repriced_as_zero() {
    let t = T::new("\"claude\"", "");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::life::start(&t.root, &b, "r1", "claude", 1).unwrap();
    cpt::life::end(&t.root, "r1", "other").unwrap();
    cpt::audit::append(
        &t.root,
        &json!({"tool":"cpt run","access":"usage","event":"usage","compartment":"company-b","run":"r1","llm":"claude",
        "models":[{"model":"claude-opus-5-5","tokens":{},"cost":null}]}),
    )
    .unwrap();
    let rows = cpt::usage::report(&t.root, Some(&Prices::parse(PRICES).unwrap()), &["compartment"], None, None).unwrap();
    assert_eq!(rows[0].cost, None);
    assert!(rows[0].unpriced.contains("claude-opus-5-5"));
}

#[test]
fn adapter_prices_cover_the_catalogues_and_respect_overrides() {
    let rates = cpt::prices::effective(None);
    let mode = Mode { per_call: true, ..Mode::default() };
    for agent in ["codex", "claude", "grok", "agy"] {
        for m in adapter::by_name(agent).unwrap().describe().model_limits {
            let cost = rates.cost(&m.model, &Tokens { input: 1, output: 1, cache_read: 1, cache_write: 1, ..Tokens::default() }, mode);
            if m.price.is_some() {
                assert!(cost.unwrap().cost > 0.0, "{agent}: {}", m.model);
            } else {
                assert!(agent == "agy" && m.model.starts_with("gemini-pro-orchestrator"), "{agent}: {}", m.model);
                assert!(cost.is_none(), "{agent}: {}", m.model);
            }
        }
    }
    let id = "gpt-6.3-astra";
    let mut t = Tokens { input: 271_000, cache_read: 500, cache_write: 500, output: 1000, ..Tokens::default() };
    assert!(close(rates.cost(id, &t, mode).unwrap().cost, 2.2132));
    t.input += 1;
    assert!(close(rates.cost(id, &t, mode).unwrap().cost, 4.406416));
    // Grok: every rate doubles from 200k; Fast long context is 1.5× of its listed rates.
    let short = Tokens { input: 100_000, output: 1_000, cache_read: 1_000, ..Tokens::default() };
    assert!(close(rates.cost("grok-4.7-build", &short, mode).unwrap().cost, 0.2065));
    let long = Tokens { input: 200_000, output: 1_000, cache_read: 1_000, ..Tokens::default() };
    assert!(close(rates.cost("grok-4.7-build", &long, mode).unwrap().cost, 0.813));
    assert!(close(rates.cost("grok-4.7-build-fast", &short, mode).unwrap().cost, 0.413));
    assert!(close(rates.cost("grok-4.7-build-fast", &long, mode).unwrap().cost, 1.2195));
    // Priority 2×, then US 1.1×, then Batch 0.8×; web search is $5 per 1000 (short context).
    let extras = Tokens { input: 100_000, web_searches: 1000, ..Tokens::default() };
    let x = rates.cost("grok-4.7", &extras, Mode { speed: Some("priority"), geo: Some("us"), batch: true, ..mode }).unwrap();
    assert!(close(x.cost, 0.2 * 2.0 * 1.1 * 0.8 + 5.0), "{x:?}");
    assert!(x.derived.iter().any(|d| d.contains("priority")) && x.derived.iter().any(|d| d.contains("US")) && x.derived.iter().any(|d| d.contains("Batch")));
    assert!(rates.find("gpt-6.3-astra-unknown").is_none());
    assert!(rates.find("gemini-4-neon-unknown").is_none());
    assert_eq!(rates.find("claude-haiku-4-5-20251001"), Some("claude-haiku-4-5"));
    assert_eq!(rates.find("claude-opus-5-5-high"), Some("claude-opus-5-5"));
    // Claude 5.6: its own entry, not the one of the shorter `claude-opus-5` its name contains.
    let claude = Tokens { input: 1_000_000, output: 1_000_000, cache_read: 1_000_000, cache_write: 1_000_000, cache_write_1h: 1_000_000, web_searches: 0 };
    for (model, id, usd) in [
        ("claude-opus-5-6", "claude-opus-5-6", 4.0 + 20.0 + 0.2 + 5.0 + 8.0),
        ("global.anthropic.claude-opus-5-6", "claude-opus-5-6", 37.2),
        ("claude-sonnet-5-6", "claude-sonnet-5-6", 2.0 + 10.0 + 0.1 + 2.5 + 4.0),
        ("claude-sonnet-5-6[1m]", "claude-sonnet-5-6", 18.6),
    ] {
        assert_eq!(rates.find(model), Some(id));
        assert!(close(rates.cost(model, &claude, mode).unwrap().cost, usd), "{model}");
    }
    // A price file without cache rates takes the model's published multiplier.
    let file =
        Prices::parse(r#"{"models":{"claude-opus-5-6":{"prompt":0.004,"completion":0.02},"claude-sonnet-5-6":{"prompt":0.002,"completion":0.01}}}"#).unwrap();
    let read = Tokens { cache_read: 1_000_000, ..Tokens::default() };
    assert!(close(file.cost("claude-opus-5-6", &read, mode).unwrap().cost, 0.2));
    assert!(close(file.cost("claude-sonnet-5-6", &read, mode).unwrap().cost, 0.1));
    // An operator's rate for one model is not the rate of a newer one whose name contains it;
    // it still covers that model's own dated ids, and an alias still covers what it names.
    let older =
        r#"{"currency":"CUR","models":{"claude-opus-5":{"prompt":9,"completion":9},"mine":{"prompt":1,"completion":1}},"aliases":{"claude-sonnet":"mine"}}"#;
    let own = cpt::prices::effective(Some(Prices::parse(&older.replace("CUR", "USD")).unwrap()));
    assert_eq!(own.find("claude-opus-5-6"), Some("claude-opus-5-6"));
    assert!(close(own.cost("claude-opus-5-6", &read, mode).unwrap().cost, 0.2));
    assert_eq!(own.find("claude-opus-5-20260701"), Some("claude-opus-5"));
    assert_eq!(own.find("claude-opus-5-high"), Some("claude-opus-5"));
    assert_eq!(own.find("claude-sonnet-5-6"), Some("mine"));
    // Another currency has no list price to use instead: the file's match stays.
    let yen = cpt::prices::effective(Some(Prices::parse(&older.replace("CUR", "JPY")).unwrap()));
    assert_eq!(yen.find("claude-opus-5-6"), Some("claude-opus-5"));
    assert_eq!(rates.find("gemini-4-neon-high"), Some("gemini-4-neon"));
    assert_eq!(rates.find("gemini-helium-xhigh"), Some("gemini-helium"));
    assert_eq!(rates.find("gemini-helium-minimal"), Some("gemini-helium"));
    assert_eq!(rates.find("models/gemini-4-hydrogen"), Some("gemini-4-hydrogen"));
    assert_eq!(rates.find("gemini-3.1-pro-preview"), Some("gemini-3.1-pro"));

    // Antigravity / Gemini: Gemini 4 keeps flat rates past 200k; 1.1x non-global; 0.5x Batch; $14/1000 grounding.
    let g4_long = Tokens { input: 250_000, cache_read: 100_000, output: 10_000, ..Tokens::default() };
    assert!(close(rates.cost("gemini-4-neon-high", &g4_long, mode).unwrap().cost, 0.75 + 0.015 + 0.15));
    assert!(close(rates.cost("gemini-helium-high", &g4_long, mode).unwrap().cost, 0.375 + 0.0075 + 0.075));
    let g4_extras = Tokens { input: 100_000, web_searches: 1000, ..Tokens::default() };
    let gx = rates.cost("gemini-4-neon", &g4_extras, Mode { geo: Some("us-central1"), batch: true, ..mode }).unwrap();
    assert!(close(gx.cost, 0.3 * 1.1 * 0.5 + 14.0), "{gx:?}");
    // Gemini 3.1 Pro: 2x input/cache and 1.5x output above 200,000 input tokens.
    let pro_short = Tokens { input: 200_000, output: 1_000, ..Tokens::default() };
    assert!(close(rates.cost("gemini-3.1-pro-preview", &pro_short, mode).unwrap().cost, 0.4 + 0.012));
    let pro_long = Tokens { input: 200_000, cache_read: 1, output: 1_000, ..Tokens::default() };
    assert!(close(rates.cost("gemini-3.1-pro-preview", &pro_long, mode).unwrap().cost, 0.8 + 0.0000004 + 0.018));
    let custom = cpt::prices::effective(Some(Prices::parse(r#"{"models":{"mine":{"prompt":1,"completion":2}},"aliases":{"gpt-6.3-astra":"mine"}}"#).unwrap()));
    assert_eq!(custom.find(id), Some("mine"));
    assert!(custom.cost(id, &t, mode).is_none(), "an override with missing cache rates stays incomplete");
    assert!(custom.find("gpt-6.2-sol").is_some());
    let eur = cpt::prices::effective(Some(Prices::parse(r#"{"currency":"EUR","models":{}}"#).unwrap()));
    assert!(eur.find(id).is_none());
}

#[test]
fn cost_prices_grok_sessions_without_a_price_file() {
    let t = T::new("\"grok\"", "");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let mut more = serde_json::Map::new();
    more.insert("agent_home".into(), json!(t.state));
    cpt::life::start_with(&t.root, &b, "r1", "grok", 1, more).unwrap();
    let now = cpt::clock::rfc3339(cpt::clock::now_unix());
    let usage = json!({
        "sessionId": "s1",
        "turns": [{ "turnNumber": 1, "endedAt": now, "modelUsage": {
            "grok-4.7-build": {
                "inputTokens": 1000, "outputTokens": 100, "cachedReadTokens": 400, "cacheCreationTokens": 100,
                "webSearchRequests": 2
            }
        }}]
    });
    // Glob is `.grok/sessions/*/*/usage.json` (folder then session id).
    let path = t.state.join(".grok/sessions/x/s1/usage.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, serde_json::to_string_pretty(&usage).unwrap()).unwrap();
    cpt::life::end(&t.root, "r1", "other").unwrap();
    let (ok, out, err) = t.cpt(&["cost"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["prices"].is_null() && v["currency"] == "USD" && v["total"]["complete"] == true, "{v}");
    // Fresh 500 × $2/1M + out 100 × $6/1M + read 400 × $0.50/1M + write 100 × $2/1M + 2 web × $0.005.
    assert!(close(v["total"]["cost"].as_f64().unwrap(), 0.012), "{v}");
}

#[test]
fn cost_prices_agy_sessions_without_a_price_file() {
    let t = T::new("\"agy\"", "");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let mut more = serde_json::Map::new();
    more.insert("agent_home".into(), json!(t.state));
    cpt::life::start_with(&t.root, &b, "r1", "agy", 1, more).unwrap();
    let now = cpt::clock::rfc3339(cpt::clock::now_unix());
    write(
        &t.state.join(".gemini/antigravity-cli/brain/c1/.system_generated/logs/transcript_full.jsonl"),
        &[
            json!({
                "step_index": 1, "source": "MODEL", "created_at": now, "model": "gemini-4-neon-high",
                "input_tokens": 1000, "cache_read_tokens": 1000, "output_tokens": 100
            }),
            json!({
                "step_index": 2, "source": "MODEL", "created_at": now, "model": "gemini-helium-high",
                "input_tokens": 1000, "cache_read_tokens": 1000, "output_tokens": 100
            }),
        ],
    );
    cpt::life::end(&t.root, "r1", "other").unwrap();
    let (ok, out, err) = t.cpt(&["cost"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["prices"].is_null() && v["currency"] == "USD" && v["total"]["complete"] == true, "{v}");
    // Neon: 1000 × $3/1M + 1000 × $0.15/1M + 100 × $15/1M = 0.00465.
    // Helium: 1000 × $1.50/1M + 1000 × $0.075/1M + 100 × $7.50/1M = 0.002325.
    assert!(close(v["total"]["cost"].as_f64().unwrap(), 0.00465 + 0.002325), "{v}");
}

#[test]
fn cost_prices_astra_rollouts_without_a_price_file_including_wasm() {
    for llm in ["codex", "external"] {
        let t = T::new(&format!("{llm:?}"), "");
        if llm == "external" {
            let module = fs::read("tests/fixtures/codex-wasm.wasm").unwrap();
            let hash = cpt::audit::sha256_hex(&module);
            fs::write(t.config.join("codex.wasm"), module).unwrap();
            fs::write(t.config.join("connections.toml"), format!("[external]\nkind='llm'\nadapter='codex.wasm'\nadapter_sha256='{hash}'\n")).unwrap();
        }
        let b = cpt::CompartmentId::new("company-b").unwrap();
        let mut more = serde_json::Map::new();
        more.insert("agent_home".into(), json!(t.state));
        cpt::life::start_with(&t.root, &b, "r1", llm, 1, more).unwrap();
        let now = cpt::clock::rfc3339(cpt::clock::now_unix());
        write(
            &t.state.join("sessions/2026/12/15/rollout.jsonl"),
            &[
                json!({"type":"turn_context","payload":{"model":"gpt-6.3-astra"}}),
                json!({"timestamp":now,"type":"event_msg","payload":{"type":"token_count","info":{
                    "total_token_usage":{"total_tokens":1100},
                    "last_token_usage":{"input_tokens":1000,"cached_input_tokens":500,"cache_write_input_tokens":100,"output_tokens":100}
                }}}),
            ],
        );
        cpt::life::end(&t.root, "r1", "other").unwrap();
        let (ok, out, err) = t.cpt(&["cost"]);
        assert!(ok, "{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(v["prices"].is_null() && v["currency"] == "USD" && v["total"]["complete"] == true, "{v}");
        assert!(close(v["total"]["cost"].as_f64().unwrap(), 0.0084), "{llm}: {v}");
        let eur = Prices::parse(r#"{"currency":"EUR","models":{}}"#).unwrap();
        let rows = cpt::usage::report(&t.root, Some(&eur), &["model"], None, None).unwrap();
        assert_eq!(rows[0].cost, None, "do not count settled USD as EUR");
    }
}
