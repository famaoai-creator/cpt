//! Remembering an answer (`cpt queue answer --remember <scope>`): the rule it derives is
//! written into the person's policy, live, and decides the next write like it — narrowed by
//! the scope (task: this connection's this tool). What cannot be a rule (an irreversible
//! write, a negative answer) is refused before anything is answered; remembered twice, the
//! very rule is there already and nothing is written twice. And `cpt autonomy allow` writes
//! a rule by hand's worth of flags, in the shadow unless --live.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

const FAKE: &str = r#"import sys, json
seen = open(sys.argv[1], "a")
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method", "")
    out = None
    if method == "initialize":
        out = {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "fake", "version": "0"}}
    elif method == "tools/call":
        seen.write(json.dumps({"tool": msg["params"]["name"], "args": msg["params"].get("arguments")}) + "\n")
        seen.flush()
        out = {"content": [{"type": "text", "text": json.dumps({"number": 7})}], "isError": False}
    elif msg.get("id") is not None:
        out = {}
    if out is not None and msg.get("id") is not None:
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": out}), flush=True)
"#;

/// The key of the launches these tests record.
const RUN_KEY: &str = "the-launch-key";
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        for d in [root.join("b"), config.clone(), state.clone()] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(base.join("fake.py"), FAKE).unwrap();
        fs::write(
            config.join("connections.toml"),
            format!(
                "[fake]\nkind = \"connector\"\ncommand = \"python3\"\nargs = [\"{}\", \"{}\"]\nreads = [\"search\"]\n\
                 effects = {{ \"create_*\" = \"reversible\", \"merge\" = \"irreversible\" }}\n",
                base.join("fake.py").display(),
                base.join("seen.jsonl").display()
            ),
        )
        .unwrap();
        fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n").unwrap();
        T { _t: t, base, root, config, state }
    }

    fn policy(&self, rules: &str) {
        fs::write(self.config.join("autonomy.toml"), format!("owner = \"P\"\n{rules}")).unwrap();
    }

    /// A launch of company-b's session.
    fn launch(&self, run: &str) {
        let mut more = serde_json::Map::new();
        more.insert("reads".into(), json!({ "fake": ["search"] }));
        // The bridge is started by what shows the launch's key.
        more.insert("key_sha256".into(), json!(cpt::life::key_sha256(RUN_KEY)));
        cpt::life::start_with(&self.root, &cpt::CompartmentId::new("company-b").unwrap(), run, "claude", 99999990, more).unwrap();
    }

    fn env(&self, c: &mut Command) {
        c.env_clear()
            .env("HOME", &self.base)
            .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()))
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_SECRET_BACKEND", "file");
    }

    /// The session's bridge of `fake` for launch `run`, given one tools/call; its answer.
    fn call(&self, run: &str, tool: &str, args: Value) -> Value {
        let call = json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": tool, "arguments": args } });
        let mut c = tree::cpt();
        c.args(["__mcp-bridge", "company-b"]);
        self.env(&mut c);
        let args_of = json!([self.base.join("fake.py"), self.base.join("seen.jsonl")]).to_string();
        c.env("CPT_SESSION", "company-b")
            .env("CPT_MCP_NAME", "fake")
            .env("CPT_RUN", run)
            .env("CPT_RUN_KEY", RUN_KEY)
            .env("CPT_ROOT", &self.root)
            .env("CPT_MCP_COMMAND", "python3")
            .env("CPT_MCP_ARGS", &args_of)
            .env("CPT_MCP_ENV", "{}")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });
        for m in std::iter::once(&init).chain(std::iter::once(&call)) {
            let _ = writeln!(stdin, "{m}");
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        drop(stdin);
        let o = child.wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        out.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["id"] == 9)
            .unwrap_or_else(|| panic!("no answer: {out} {}", String::from_utf8_lossy(&o.stderr)))
    }

    /// cpt run by the console the person granted (or not), in the tree.
    fn cpt(&self, args: &[&str], grant: Option<&str>) -> (bool, Value, String) {
        let mut c = tree::cpt();
        c.args(args).current_dir(&self.root).stdin(Stdio::null());
        self.env(&mut c);
        if let Some(g) = grant {
            c.env("CPT_CONSOLE_GRANT", g);
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// A console grant of the test process, as `cpt console grant` keeps it (no terminal here).
    fn grant(&self) -> String {
        let now = cpt::clock::now_unix();
        let g = json!({ "id": "g-0a1b", "sha256": cpt::audit::sha256_hex(SECRET.as_bytes()), "pid": std::process::id(), "pid_started": cpt::life::process_started(std::process::id()),
                        "root": self.root, "by": "person:t", "created": now, "expires": now + 3600 });
        fs::create_dir_all(self.state.join("console-grants")).unwrap();
        fs::write(self.state.join("console-grants/g-0a1b.json"), g.to_string()).unwrap();
        format!("g-0a1b.{SECRET}")
    }

    fn seen(&self) -> Vec<Value> {
        fs::read_to_string(self.base.join("seen.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    /// The queue's questions as `cpt queue` lists them.
    fn queue(&self) -> Vec<Value> {
        let (ok, v, all) = self.cpt(&["queue"], None);
        assert!(ok, "{all}");
        v["items"].as_array().cloned().unwrap_or_default()
    }

    /// The open decision question about subject `prefix` (its id).
    fn question(&self, prefix: &str) -> String {
        self.queue()
            .into_iter()
            .find(|q| q["kind"] == "decide" && q["subject"].as_str().unwrap_or_default().starts_with(prefix))
            .and_then(|q| q["id"].as_str().map(str::to_owned))
            .unwrap_or_else(|| panic!("no question about {prefix}"))
    }

    fn policy_text(&self) -> String {
        fs::read_to_string(self.config.join("autonomy.toml")).unwrap_or_default()
    }
}

fn text(answer: &Value) -> String {
    answer["result"]["content"][0]["text"].as_str().or(answer["error"]["message"].as_str()).unwrap_or_default().to_owned()
}

#[test]
fn a_delivered_write_remembered_as_task_writes_a_live_rule_that_decides_the_next_one() {
    let t = T::new();
    t.policy("");
    t.launch("r1");
    let a = t.call("r1", "create_issue", json!({ "title": "x" }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    assert!(t.seen().is_empty(), "the connector saw a deferred write");
    let q = t.question("act:");
    let grant = t.grant();
    let (ok, v, all) = t.cpt(&["queue", "answer", &q, "deliver", "--remember", "task"], Some(&grant));
    assert!(ok, "{all}");
    assert_eq!(v["remember"]["scope"], "task", "{v}");
    assert!(v["remember"]["rule"].as_str().unwrap().starts_with("r-"), "{v}");
    assert_eq!(v["remember"]["mode"], "live", "{v}");
    assert_eq!(t.seen().len(), 1, "the answer delivered the write");
    // The rule: act in company-b, of connection fake, tool create_issue, live, sampled.
    let policy = t.policy_text();
    assert!(policy.contains("decision = \"act\""), "{policy}");
    assert!(policy.contains("compartment = \"company-b\""), "{policy}");
    assert!(policy.contains("to = [\"fake\"]"), "{policy}");
    assert!(policy.contains("tools = [\"create_issue\"]"), "{policy}");
    assert!(policy.contains("mode = \"live\""), "{policy}");
    assert!(policy.contains("sample = 0.05"), "{policy}");
    assert!(!policy.contains("irreversible"), "{policy}");
    // Writing it is audited, in the person's name.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let row = log.iter().find(|l| l["event"] == "policy-changed").unwrap_or_else(|| panic!("no policy-changed row: {log:?}"));
    assert_eq!(row["tool"], "cpt autonomy");
    // And the next write of the same tool is the rule's: inline, no question.
    let a = t.call("r1", "create_issue", json!({ "title": "y" }));
    assert!(text(&a).contains("number"), "{a}");
    assert_eq!(t.seen().len(), 2);
    let open_acts = t.queue().into_iter().filter(|q| q["subject"].as_str().unwrap_or_default().starts_with("act:") && q["state"] == "open").count();
    assert_eq!(open_acts, 0, "no act waits: {:?}", t.queue());
}

#[test]
fn an_irreversible_write_is_not_derived_from_and_the_answer_is_not_given() {
    let t = T::new();
    t.policy("");
    t.launch("r1");
    let a = t.call("r1", "merge", json!({ "pr": 7 }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    let q = t.question("act:");
    let grant = t.grant();
    let (ok, _, all) = t.cpt(&["queue", "answer", &q, "deliver", "--remember", "task"], Some(&grant));
    assert!(!ok, "{all}");
    assert!(all.contains("irreversible"), "{all}");
    // Nothing answered, nothing written: the question still waits.
    assert!(!t.policy_text().contains("[[rule]]"), "{}", t.policy_text());
    assert_eq!(t.question("act:"), q);
    assert!(t.seen().is_empty());
}

#[test]
fn a_write_that_spends_is_not_derived_from_but_the_person_may_answer_it() {
    let t = T::new();
    t.policy("");
    let connections = t.config.join("connections.toml");
    let spend = "spend = { create_order = { amount = \"total\", currency = \"currency\", to = \"payee\" } }\n";
    fs::write(&connections, fs::read_to_string(&connections).unwrap() + spend).unwrap();
    t.launch("r1");
    let a = t.call("r1", "create_order", json!({ "total": 300, "currency": "JPY", "payee": "a:1" }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    let (q, grant) = (t.question("act:"), t.grant());
    let (ok, _, all) = t.cpt(&["queue", "answer", &q, "deliver", "--remember", "always"], Some(&grant));
    assert!(!ok && all.contains("with its limits"), "{all}");
    assert!(!t.policy_text().contains("[[rule]]") && t.seen().is_empty());
    let (ok, _, all) = t.cpt(&["queue", "answer", &q, "deliver"], Some(&grant));
    assert!(ok && t.seen().len() == 1, "{all}");
}

#[test]
fn a_negative_answer_with_remember_is_refused_before_answering() {
    let t = T::new();
    t.policy("");
    t.launch("r1");
    let a = t.call("r1", "create_issue", json!({ "title": "x" }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    let q = t.question("act:");
    let grant = t.grant();
    let (ok, _, all) = t.cpt(&["queue", "answer", &q, "withdraw", "--remember", "always"], Some(&grant));
    assert!(!ok, "{all}");
    assert!(all.contains("delivering"), "{all}");
    assert_eq!(t.question("act:"), q, "the question was not answered");
}

#[test]
fn remembered_twice_the_very_rule_is_there_already() {
    let t = T::new();
    t.policy("");
    t.launch("r1");
    // Two writes of one tool wait (made before any rule): each is its own question.
    let a = t.call("r1", "create_issue", json!({ "title": "x" }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    let a = t.call("r1", "create_issue", json!({ "title": "x2" }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    let grant = t.grant();
    let mut qs: Vec<String> = t
        .queue()
        .into_iter()
        .filter(|q| q["kind"] == "decide" && q["subject"].as_str().unwrap_or_default().starts_with("act:"))
        .filter_map(|q| q["id"].as_str().map(str::to_owned))
        .collect();
    qs.sort();
    assert_eq!(qs.len(), 2, "{qs:?}");
    let (ok, v, all) = t.cpt(&["queue", "answer", &qs[0], "deliver", "--remember", "task"], Some(&grant));
    assert!(ok, "{all}");
    let rule = v["remember"]["rule"].as_str().unwrap().to_owned();
    assert!(v["remember"]["already_there"].is_null(), "{v}");
    // The same derivation for the other question: the very rule is there already.
    let (ok, v, all) = t.cpt(&["queue", "answer", &qs[1], "deliver", "--remember", "task"], Some(&grant));
    assert!(ok, "{all}");
    assert_eq!(v["remember"]["rule"].as_str().unwrap(), &rule, "{v}");
    assert_eq!(v["remember"]["already_there"], true, "{v}");
    assert_eq!(t.policy_text().matches("[[rule]]").count(), 1, "{}", t.policy_text());
    assert_eq!(t.seen().len(), 2, "both writes delivered");
}

#[test]
fn autonomy_allow_writes_a_shadow_rule_and_live_when_asked() {
    let t = T::new();
    t.policy("");
    let grant = t.grant();
    // Shadow by default.
    let (ok, v, all) = t.cpt(&["autonomy", "allow", "send", "--compartment", "company-b", "--to", "out"], Some(&grant));
    assert!(ok, "{all}");
    assert_eq!(v["mode"], "shadow", "{v}");
    let policy = t.policy_text();
    assert!(policy.contains("decision = \"send\""), "{policy}");
    assert!(policy.contains("mode = \"shadow\""), "{policy}");
    assert!(policy.contains("to = [\"out\"]"), "{policy}");
    // Live when asked, and the same rule twice is refused.
    let (ok, v, all) = t.cpt(&["autonomy", "allow", "act", "--compartment", "company-b", "--live"], Some(&grant));
    assert!(ok, "{all}");
    assert_eq!(v["mode"], "live", "{v}");
    let (ok, _, all) = t.cpt(&["autonomy", "allow", "act", "--compartment", "company-b", "--live"], Some(&grant));
    assert!(!ok && all.contains("already"), "{all}");
    // Not a delegable decision: refused as usage.
    let (ok, _, all) = t.cpt(&["autonomy", "allow", "policy"], Some(&grant));
    assert!(!ok, "{all}");
    // Nobody's console: not the person's.
    let (ok, _, all) = t.cpt(&["autonomy", "allow", "act"], None);
    assert!(!ok && all.contains("for a person"), "{all}");
}

#[test]
fn a_scope_the_decision_has_no_use_for_is_refused() {
    let t = T::new();
    t.policy("");
    t.launch("r1");
    let a = t.call("r1", "create_issue", json!({ "title": "x" }));
    assert!(text(&a).contains("Not done yet"), "{a}");
    let q = t.question("act:");
    let grant = t.grant();
    // A bad scope word is usage; a decision without a policy is guided to init.
    let (ok, _, all) = t.cpt(&["queue", "answer", &q, "deliver", "--remember", "sometimes"], Some(&grant));
    assert!(!ok && all.contains("once, task, connection"), "{all}");
    assert_eq!(t.question("act:"), q);
}
