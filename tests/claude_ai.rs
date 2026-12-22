//! A compartment's claude.ai connectors used from another LLM's session, through cpt: one call,
//! exactly as asked, judged by the label and recorded.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

struct T {
    _t: tree::Tree,
    root: PathBuf,
    state: PathBuf,
    bin: PathBuf,
}

const LISTING: &str = r#"{"type":"system","subtype":"init","mcp_servers":[{"name":"claude.ai Gmail","status":"connected","source":"claudeai"}],"tools":["Read","ToolSearch","mcp__claude_ai_Gmail__search_threads","mcp__claude_ai_Gmail__get_thread","mcp__claude_ai_Slack__post","mcp__cpt__read"]}
{"type":"assistant","message":{"content":[{"type":"text","text":"DONE"}]}}
{"type":"result","total_cost_usd":0.001}"#;

fn call_transcript(input: &str, error: bool) -> String {
    format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"t1","name":"ToolSearch","input":{{}}}}]}}}}
{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"t2","name":"mcp__claude_ai_Gmail__search_threads","input":{input}}}]}}}}
{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t2","is_error":{error},"content":[{{"type":"text","text":"3 threads from ACME"}}]}}]}}}}
{{"type":"result","total_cost_usd":0.002}}"#
    )
}

/// A call whose answer Claude Code saved to `path` (`@SPILL@`: where the run saved it).
fn spilled_transcript(input: &str, path: &str) -> String {
    format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"t2","name":"mcp__claude_ai_Gmail__search_threads","input":{input}}}]}}}}
{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t2","is_error":false,"content":[{{"type":"text","text":"Error: result (300,000 characters) exceeds maximum allowed tokens. Output has been saved to {path}. Format: JSON"}}]}}]}}}}
{{"type":"result","total_cost_usd":0.002}}"#
    )
}

fn tree(allow: &str) -> T {
    let t = tree::Tree::new();
    t.label("company-a", "company-a", "");
    t.label("company-b", "company-b", &format!("allow = [{allow}]\n[role.mail]\nconnections = [\"claude-ai:Gmail\"]\nllms = []\n"));
    fs::create_dir_all(t.state.join("agents/company-b")).unwrap();
    let bin = t.base.join("bin");
    // A fake claude: records its arguments and environment, prints the transcript in ./answer.
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = mcp ]; then printf 'claude.ai Gmail: https://g - \\342\\234\\223 Connected\\nclaude.ai Slack: https://s - \\342\\234\\223 Connected\\n'; exit 0; fi\n\
         printf '%s\\n' \"$@\" > '{b}/args'\nenv > '{b}/env'\npwd > '{b}/cwd'\n\
         d=\"$CLAUDE_CONFIG_DIR/projects/$(pwd | tr / -)/tool-results\"; mkdir -p \"$d\"; printf 'the whole answer' > \"$d/r.txt\"\n\
         sed -e \"s#@SPILL@#$d/r.txt#g\" -e \"s#@HOME@#$CLAUDE_CONFIG_DIR#g\" '{b}/answer'\n",
        b = bin.display()
    );
    tree::program(&bin.join("claude"), &script);
    T { root: t.root.clone(), state: t.state.clone(), bin, _t: t }
}

impl T {
    /// The cpt MCP server of a company-b session: the answers to `calls`, in order.
    fn mcp(&self, role: Option<&str>, calls: &[Value]) -> Vec<Value> {
        let mut c = tree::cpt();
        c.arg("mcp").current_dir(self.root.join("company-b")).env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()));
        c.env("CPT_SESSION", "company-b").env("CPT_RUN", "r1").env("CPT_STATE_DIR", &self.state).env("CPT_CONFIG_DIR", self.state.join("cfg"));
        c.env("ANTHROPIC_API_KEY", "sk-from-the-shell").env("HOME", &self.state).env_remove("CPT_ROLE");
        if let Some(r) = role {
            c.env("CPT_ROLE", r);
        }
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for (i, call) in calls.iter().enumerate() {
            let msg = if call["method"].is_string() { call.clone() } else { json!({ "jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": call }) };
            writeln!(stdin, "{msg}").unwrap();
        }
        drop(stdin);
        let o = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn answer(&self, text: &str) {
        fs::write(self.bin.join("answer"), text).unwrap();
        let _ = fs::remove_file(self.bin.join("args"));
    }

    fn ran(&self) -> Option<String> {
        fs::read_to_string(self.bin.join("args")).ok()
    }
}

fn text(r: &Value) -> (bool, String) {
    (r["result"]["isError"] != true, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

fn call(tool: &str, args: Value) -> Value {
    json!({ "name": tool, "arguments": args })
}

#[test]
fn another_llm_calls_one_allowed_connector_through_the_compartments_claude() {
    let t = tree("\"codex\", \"claude\", \"claude-ai:Gmail\"");
    // Offered because the label allows a claude.ai connector.
    let list = t.mcp(None, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })]);
    let names: Vec<&str> = list[0]["result"]["tools"].as_array().unwrap().iter().filter_map(|x| x["name"].as_str()).collect();
    assert!(names.contains(&"claude_ai_call") && names.contains(&"claude_ai_tools"), "{names:?}");

    // Listing: only this connector's tools, by ToolSearch.
    t.answer(LISTING);
    let r = t.mcp(None, &[call("claude_ai_tools", json!({ "connector": "Gmail" }))]);
    let (ok, out) = text(&r[0]);
    assert!(ok, "{out}");
    assert!(out.contains("search_threads") && out.contains("get_thread") && !out.contains("post"), "{out}");
    let args = t.ran().unwrap();
    assert!(args.contains("--max-turns\n1\n") && args.contains("--permission-mode\ndontAsk"), "{args}");
    assert!(fs::read_to_string(t.bin.join("env")).unwrap().contains("MCP_CONNECTION_NONBLOCKING=false"), "waits for the connectors");
    // A listing that called a tool is not kept.
    t.answer(&call_transcript(r#"{"query":"x"}"#, false));
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_tools", json!({ "connector": "Gmail" }))])[0]);
    assert!(!ok && out.contains("the listing called"), "{out}");

    // One call: the raw result, from a run that allowed only that tool.
    let wanted = json!({ "query": "from:acme" });
    t.answer(&call_transcript(&wanted.to_string(), false));
    let r = t.mcp(None, &[call("claude_ai_call", json!({ "connector": "Gmail", "tool": "search_threads", "arguments": wanted }))]);
    let (ok, out) = text(&r[0]);
    assert!(ok && out == "3 threads from ACME", "{out}");
    let args = t.ran().unwrap();
    for want in ["--allowedTools\nmcp__claude_ai_Gmail__search_threads\n", "--setting-sources\nproject", "--disallowedTools\nBash"] {
        assert!(args.contains(want), "{want} in {args}");
    }
    // The call keeps its session until it ends (an answer saved to a file is read back from
    // it), and cpt removes what the run left in the sign-in's folder.
    assert!(!args.contains("--no-session-persistence"), "{args}");
    let projects = t.state.join("agents/company-b/projects");
    assert!(fs::read_dir(&projects).map(|d| d.flatten().all(|e| !e.file_name().to_string_lossy().contains("cpt-claude-ai"))).unwrap_or(true));
    let env = fs::read_to_string(t.bin.join("env")).unwrap();
    assert!(env.contains(&format!("CLAUDE_CONFIG_DIR={}", t.state.join("agents/company-b").display())), "the compartment's own sign-in");
    assert!(!env.contains("sk-from-the-shell") && !env.contains("CPT_SESSION"), "no LLM settings of the shell: {env}");
    assert!(!fs::read_to_string(t.bin.join("cwd")).unwrap().contains("company-b"), "run in an empty folder");

    // The model changed the arguments, or the connector failed: nothing is kept.
    t.answer(&call_transcript(r#"{"query":"from:acme OR from:other"}"#, false));
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_call", json!({ "connector": "Gmail", "tool": "search_threads", "arguments": wanted }))])[0]);
    assert!(!ok && out.contains("changed the arguments") && !out.contains("ACME"), "{out}");
    t.answer(&call_transcript(&wanted.to_string(), true));
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_call", json!({ "connector": "Gmail", "tool": "search_threads", "arguments": wanted }))])[0]);
    assert!(!ok && out.contains("connector failed"), "{out}");

    // Another connector, or another connector's tool: refused before Claude runs.
    t.answer(LISTING);
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_call", json!({ "connector": "Slack", "tool": "post", "arguments": {} }))])[0]);
    assert!(!ok && out.contains("'claude-ai:Slack'") && t.ran().is_none(), "{out}");
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_call", json!({ "connector": "Gmail", "tool": "mcp__claude_ai_Slack__post" }))])[0]);
    assert!(!ok && out.contains("not a tool of claude-ai:Gmail") && t.ran().is_none(), "{out}");

    // A tool that changes something has no person to approve it here: refused.
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_call", json!({ "connector": "Gmail", "tool": "send_message", "arguments": {} }))])[0]);
    assert!(!ok && out.contains("only reads") && t.ran().is_none(), "{out}");
    use cpt::adapter::builtin::claude_ai::reads;
    for r in ["search_threads", "getThread", "listLabels", "mcp__claude_ai_Gmail__get_profile", "guide"] {
        assert!(reads(r), "{r}");
    }
    for w in ["send_message", "createDraft", "search_and_delete", "batch", "do_thing", "update", "export"] {
        assert!(!reads(w), "{w}");
    }

    // Recorded, allowed or not, with a hash of the arguments.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let rows: Vec<_> = log.iter().filter(|l| l["via"] == "claude_ai_call").collect();
    assert!(rows.iter().any(|l| l["connection"] == "claude-ai:Slack" && l["allowed"] == false));
    assert!(rows.iter().any(|l| l["connection"] == "claude-ai:Gmail" && l["allowed"] == true && l["cost_usd"] == 0.002));
    assert!(!serde_json::to_string(&rows).unwrap().contains("from:acme"));
}

/// What `cpt hook claude` answers a company-b session (as `role`) that calls `tool` in a Claude
/// Code session of its own: the decision ("allow", "deny", or "" when the hook says nothing
/// and Claude Code's own question is what is left) and the reason.
fn hook_says(t: &T, role: Option<&str>, tool: &str) -> (String, String) {
    let cwd = t.root.join("company-b");
    let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": cwd, "tool_name": tool, "tool_input": { "query": "from:acme" } });
    hook_answer(t, role, None, &payload.to_string())
}

/// `run`: the launch the session says it is (`CPT_RUN`, with its tree as `CPT_ROOT`), as a
/// session `cpt run` started does; `None`: a session with the hook alone.
fn hook_answer(t: &T, role: Option<&str>, run: Option<&str>, payload: &str) -> (String, String) {
    hook_for(t, &["claude"], role, run, payload)
}

fn hook_for(t: &T, adapter: &[&str], role: Option<&str>, run: Option<&str>, payload: &str) -> (String, String) {
    let mut c = tree::cpt();
    c.arg("hook").args(adapter).current_dir(t.root.join("company-b"));
    c.env("CPT_SESSION", "company-b").env("CPT_STATE_DIR", &t.state).env("CPT_CONFIG_DIR", &t._t.config).env("HOME", &t.state);
    c.env_remove("CPT_ROLE").env_remove("CPT_ROOT").env_remove("CPT_RUN").env_remove("CPT_RUN_KEY");
    if let Some(r) = role {
        c.env("CPT_ROLE", r);
    }
    if let Some(r) = run {
        c.env("CPT_RUN", r).env("CPT_ROOT", &t.root);
    }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
    let h = &v["hookSpecificOutput"];
    (h["permissionDecision"].as_str().unwrap_or_default().to_owned(), h["permissionDecisionReason"].as_str().unwrap_or_default().to_owned())
}

#[test]
fn the_hook_answers_allow_for_the_calls_cpts_settings_allow_and_for_no_other() {
    let t = tree("\"codex\", \"claude\", \"claude-ai:Gmail\"");
    t._t.label(
        "company-b",
        "company-b",
        "allow = [\"codex\", \"claude\", \"claude-ai:Gmail\"]\n[role.mail]\nconnections = [\"claude-ai:Gmail\"]\n[role.reader]\nconnections = []\n",
    );
    let connections = |text: &str| fs::write(t._t.config.join("connections.toml"), text).unwrap();
    let (search, get) = ("mcp__claude_ai_Gmail__search_threads", "mcp__claude_ai_Gmail__get_thread");
    connections("[reads]\n\"claude-ai:Gmail\" = [\"search_*\", \"get_*\"]\n");

    // The label, the role and `reads` allow it: the hook answers for the person, so the call
    // goes on with nobody there. It is in the log.
    for role in [None, Some("mail")] {
        let (decision, why) = hook_says(&t, role, search);
        assert_eq!(decision, "allow", "{why}");
        assert!(why.contains("claude-ai:Gmail") && why.contains("search_threads"), "{why}");
    }
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|l| l["tool"] == search && l["connection"] == "claude-ai:Gmail" && l["allowed"] == true));

    // What the settings refuse is refused, not asked: a tool outside `reads`, a connector
    // outside the label, a role that does not use the connector.
    let (decision, why) = hook_says(&t, None, "mcp__claude_ai_Gmail__send_message");
    assert!(decision == "deny" && why.contains("send_message"), "{decision}: {why}");
    // A tool is matched by its whole name, not by what follows its last `__`.
    let (decision, why) = hook_says(&t, None, "mcp__claude_ai_Gmail__send__get_receipt");
    assert!(decision == "deny" && why.contains("send__get_receipt"), "{decision}: {why}");
    let (decision, why) = hook_says(&t, None, "mcp__claude_ai_Slack__search");
    assert!(decision == "deny" && why.contains("claude-ai:Slack"), "{decision}: {why}");
    let (decision, why) = hook_says(&t, Some("reader"), search);
    assert!(decision == "deny" && why.contains("the role 'reader' does not use"), "{decision}: {why}");

    // The operator keeps a person deciding some tools: the hook judges the call and says
    // nothing, so Claude Code asks (and refuses where nobody answers). The others go on.
    connections("[reads]\n\"claude-ai:Gmail\" = [\"search_*\", \"get_*\"]\n[confirm]\n\"claude-ai:Gmail\" = [\"get_*\"]\n");
    assert_eq!(hook_says(&t, None, get).0, "");
    assert_eq!(hook_says(&t, None, search).0, "allow");
    connections("[reads]\n\"claude-ai:Gmail\" = [\"search_*\", \"get_*\"]\n[confirm]\n\"claude-ai\" = [\"*\"]\n");
    assert_eq!(hook_says(&t, None, search).0, "", "every tool of every claude.ai connector");
    // `confirm` only narrows: what is refused stays refused.
    assert_eq!(hook_says(&t, None, "mcp__claude_ai_Gmail__send_message").0, "deny");

    // A hook that cannot decide lets nothing through: settings it cannot read, a payload it
    // cannot read.
    connections("[reads\n");
    assert_eq!(hook_says(&t, None, search).0, "deny");
    connections("[reads]\n\"claude-ai:Gmail\" = [\"search_*\"]\n");
    assert_eq!(hook_answer(&t, None, None, "{ not json").0, "deny");
    // And nothing stands in for a hook that did not answer at all (it crashed, it was
    // killed): the launch writes no permission for a claude.ai connector, only for the
    // connectors cpt starts, which have cpt's bridge on their data path.
    use cpt::adapter::Adapter;
    let mut rules = cpt::adapter::Rules { claude_ai: true, ..Default::default() };
    for name in ["cpt", "dev"] {
        rules.servers.insert(name.into(), json!({}));
    }
    let launch = cpt::adapter::builtin::claude::Claude.launch(&rules).unwrap();
    assert!(launch.args.contains(&"--allowedTools=mcp__dev".to_owned()), "{:?}", launch.args);
    assert!(!format!("{:?} {}", launch.args, launch.settings).contains("claude_ai"), "{:?} {}", launch.args, launch.settings);

    // The setting is for a sign-in's connectors only.
    let e = cpt::connect::Connections::parse("[confirm]\ngmail = [\"send_*\"]\n").unwrap_err();
    assert!(e.message.contains("confirm.gmail"), "{e}");
    let e = cpt::connect::Connections::parse("[confirm]\nkind = \"connector\"\ncommand = \"x\"\n").unwrap_err();
    assert!(e.message.contains("rename it"), "{e}");
    let c = cpt::connect::Connections::parse("[confirm]\n\"claude-ai:Gmail\" = [\"get_*\"]\n").unwrap();
    assert_eq!(c.confirm["claude-ai:Gmail"], ["get_*"]);
}

/// A session `cpt run` started: `reads` and `confirm` are the ones its launch recorded, not
/// what connections.toml says now.
#[test]
fn a_launched_session_is_held_to_the_reads_and_confirm_of_its_launchs_record() {
    let t = tree("\"codex\", \"claude\", \"claude-ai:Gmail\"");
    let connections = |text: &str| fs::write(t._t.config.join("connections.toml"), text).unwrap();
    let (search, get) = ("mcp__claude_ai_Gmail__search_threads", "mcp__claude_ai_Gmail__get_thread");
    let me = cpt::CompartmentId::new("company-b").unwrap();
    let launch = |run: &str, more: Value| {
        let Value::Object(more) = more else { unreachable!() };
        cpt::life::start_with(&t.root, &me, run, "claude", std::process::id(), more).unwrap();
    };
    let says = |run: &str, tool: &str| {
        let payload = json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": t.root.join("company-b"), "tool_name": tool, "tool_input": {} });
        hook_answer(&t, None, Some(run), &payload.to_string())
    };

    // The record keeps a person deciding `get_*`; the file, changed since, no longer does.
    launch("run-1-1", json!({ "reads": { "claude-ai:Gmail": ["search_*", "get_*"] }, "confirm": { "claude-ai:Gmail": ["get_*"] } }));
    connections("[reads]\n\"claude-ai:Gmail\" = [\"search_*\", \"get_*\"]\n");
    assert_eq!(says("run-1-1", search).0, "allow");
    assert_eq!(says("run-1-1", get).0, "", "the launch's confirm holds");

    // The record keeps nobody deciding; the file, changed since, asks for every tool: that
    // is for the next launch. The same for `reads`: a tool the file adds is not this launch's.
    launch("run-1-2", json!({ "reads": { "claude-ai:Gmail": ["search_*"] }, "confirm": {} }));
    connections("[reads]\n\"claude-ai:Gmail\" = [\"search_*\", \"get_*\"]\n[confirm]\n\"claude-ai\" = [\"*\"]\n");
    assert_eq!(says("run-1-2", search).0, "allow");
    let (decision, why) = says("run-1-2", get);
    assert!(decision == "deny" && why.contains("get_thread"), "{decision}: {why}");

    // A launch from before cpt refused a pattern that is none (`**` once took the tools
    // that start with a literal '*'): it keeps the person deciding, never the hook.
    launch("run-1-4", json!({ "reads": { "claude-ai:Gmail": ["search_*"] }, "confirm": { "claude-ai:Gmail": ["**"] } }));
    assert_eq!(says("run-1-4", search).0, "", "a confirm pattern that is none keeps the person deciding");

    // A launch the log does not have: nothing is allowed in its name.
    assert_eq!(says("run-1-3", search).0, "deny");
}

#[test]
fn a_spilled_answer_is_read_back_from_the_run_and_a_note_naming_another_file_is_refused() {
    let t = tree("\"codex\", \"claude\", \"claude-ai:Gmail\"");
    let wanted = json!({ "query": "from:acme" });
    let ask = || call("claude_ai_call", json!({ "connector": "Gmail", "tool": "search_threads", "arguments": wanted }));
    // The run saved the answer to a file: it is read back, and nothing of the run is left.
    t.answer(&spilled_transcript(&wanted.to_string(), "@SPILL@"));
    let (ok, out) = text(&t.mcp(None, &[ask()])[0]);
    assert!(ok && out == "the whole answer", "{out}");
    let projects = t.state.join("agents/company-b/projects");
    assert!(fs::read_dir(&projects).map(|d| d.count() == 0).unwrap_or(true), "the run's folder is removed");
    // The note is the connector's text: one naming the sign-in's own files is not followed.
    let secret = t.state.join("agents/company-b/.credentials.json");
    fs::write(&secret, "{\"token\":\"s3cret\"}").unwrap();
    t.answer(&spilled_transcript(&wanted.to_string(), "@HOME@/.credentials.json"));
    let (ok, out) = text(&t.mcp(None, &[ask()])[0]);
    assert!(!ok && !out.contains("s3cret") && out.contains("not read"), "{out}");
    assert!(secret.exists(), "the sign-in's file is left alone");
}

#[test]
fn the_label_must_allow_claude_too_and_a_role_narrows() {
    // The connector alone: its data would pass through Claude, which the label does not allow.
    let t = tree("\"codex\", \"claude-ai:Gmail\"");
    t.answer(LISTING);
    let (ok, out) = text(&t.mcp(None, &[call("claude_ai_tools", json!({ "connector": "Gmail" }))])[0]);
    assert!(!ok && out.contains("claude-ai:<name> and claude"), "{out}");
    assert!(t.ran().is_none());

    // A role that uses the connector but no LLM of the label: refused.
    let t = tree("\"codex\", \"claude\", \"claude-ai\"");
    t.answer(LISTING);
    let (ok, out) = text(&t.mcp(Some("mail"), &[call("claude_ai_tools", json!({ "connector": "Gmail" }))])[0]);
    assert!(!ok && out.contains("role"), "{out}");

    // Nothing of claude.ai in the label: the tools are not offered.
    let t = tree("\"codex\"");
    let list = t.mcp(None, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })]);
    assert!(!list[0].to_string().contains("claude_ai_call"));
    assert_eq!(cpt::adapter::builtin::claude_ai::server_name("Google Drive"), "claude_ai_Google_Drive");
    assert_eq!(cpt::adapter::builtin::claude_ai::server_name("Monday.com"), "claude_ai_Monday_com");
    assert_eq!(cpt::adapter::builtin::claude_ai::allow_name(&cpt::adapter::builtin::claude_ai::server_name("Monday.com")), "claude-ai:Monday_com");
    let list = cpt::adapter::builtin::claude_ai::connectors("claude.ai Google Drive: https://x - ✓ Connected\nclaude.ai Monday.com: https://y - ✓ Connected\n");
    assert_eq!(cpt::adapter::builtin::claude_ai::find(&list, "google-drive").map(|c| c.name.as_str()), Some("Google Drive"));
    assert_eq!(cpt::adapter::builtin::claude_ai::find(&list, "claude-ai:Monday_com").map(|c| c.name.as_str()), Some("Monday.com"));
    assert!(cpt::adapter::builtin::claude_ai::find(&list, "google").is_none());
    let _ = Path::new("");
}

#[test]
fn hosted_call_checks_the_provider_against_the_runs_origins() {
    let t = tree("\"codex\", \"claude\", \"claude-ai:Gmail\"");
    fs::write(t.root.join("company-a/.label.toml"), "compartment='company-a'\nallow=['claude-ai:Gmail']\n").unwrap();
    cpt::audit::append(&t.root, &json!({"allowed":true,"access":"read","run":"r1","agreement":"nda","compartment":"company-a"})).unwrap();
    let r = t.mcp(None, &[call("claude_ai_call", json!({"connector":"Gmail","tool":"search_threads"}))]);
    let (ok, out) = text(&r[0]);
    assert!(!ok && out.contains("company-a") && out.contains("'claude'"), "{out}");
    assert!(t.ran().is_none());
}

#[test]
fn wasm_hook_keeps_the_hosted_read_confirmation_boundary() {
    let t = tree(r#""guest", "claude", "claude-ai:Gmail""#);
    let file = t._t.config.join("guest.wasm");
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-wasm.wasm"), &file).unwrap();
    let pin = cpt::runtime::sha256_file(&file).unwrap();
    fs::write(
        t._t.config.join("connections.toml"),
        format!(
            r#"
[guest]
kind="llm"
adapter="guest.wasm"
adapter_sha256="{pin}"
[reads]
"claude-ai:Gmail"=["search_*","get_*"]
[confirm]
"claude-ai:Gmail"=["get_*"]
"#
        ),
    )
    .unwrap();
    for (tool, expected) in [("search_threads", "allow"), ("get_thread", ""), ("send_message", "deny")] {
        let payload = json!({"hook_event_name":"PreToolUse","session_id":"s1","cwd":t.root.join("company-b"),
          "tool_name":format!("mcp__claude_ai_Gmail__{tool}"),"tool_input":{"query":"from:acme"}});
        let (decision, why) = hook_for(&t, &["llm", "guest"], None, None, &payload.to_string());
        assert_eq!(decision, expected, "{tool}: {why}");
    }
}
