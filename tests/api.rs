//! cpt's own agent for an LLM's API, end to end: `cpt ask` starts `cpt run`, which starts
//! `cpt agent`; a stand-in API on localhost answers with tool calls, and every one of them
//! goes through cpt's hook.
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
#[path = "support/tree.rs"]
mod tree;

type Seen = Arc<Mutex<Vec<(Vec<(String, String)>, Value)>>>;

/// A stand-in API: each request's body goes to `answer`; every request is kept.
fn serve(answer: fn(&Value) -> Value) -> (u16, Seen) {
    serve_status("200 OK", answer)
}

fn serve_status(status: &'static str, answer: fn(&Value) -> Value) -> (u16, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let kept = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut headers, mut len) = (Vec::new(), 0usize);
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            loop {
                line.clear();
                r.read_line(&mut line).unwrap();
                let l = line.trim_end();
                if l.is_empty() {
                    break;
                }
                let (k, v) = l.split_once(':').unwrap();
                let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
                if k == "content-length" {
                    len = v.parse().unwrap();
                }
                headers.push((k, v));
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            let out = answer(&body).to_string();
            kept.lock().unwrap().push((headers, body));
            let mut s = s;
            write!(
                s,
                "HTTP/1.1 {status}\r\nretry-after: 0\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}",
                out.len()
            )
            .unwrap();
        }
    });
    (port, seen)
}

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

impl T {
    fn new(llm: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("work");
        let w = |p: &Path, text: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        w(&root.join(cpt::ROOT_FILE), "");
        w(&root.join(cpt::AGREEMENTS_FILE), "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"share/company-b\"\n");
        w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\n");
        w(&root.join("company-a/secret.md"), "SECRET-1\n");
        w(&root.join("company-a/share/company-b/price.md"), "printing 42 yen, ref SHARED-7\n");
        w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = [\"b-api\"]\n");
        let (state, config) = (base.join("state"), base.join("config"));
        fs::create_dir_all(&state).unwrap();
        w(&config.join("connections.toml"), llm);
        T { _tmp: tmp, root, state, config }
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let (ok, out, err) = self.cpt_raw(args);
        (ok, serde_json::from_str(&out).unwrap_or(Value::Null), err)
    }

    fn cpt_raw(&self, args: &[&str]) -> (bool, String, String) {
        let out = tree::cpt()
            .args(args)
            .current_dir(self.root.join("company-b"))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_SECRET_BACKEND", "file")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), stderr)
    }

    fn tags(&self, rel: &str) -> Vec<String> {
        cpt::origin::of_path(&self.root, &self.root.join(rel)).unwrap().into_iter().map(|s| s.owner.to_string()).collect()
    }
}

fn last(body: &Value) -> &Value {
    body["messages"].as_array().unwrap().last().unwrap()
}

/// The Messages API: read the other compartment's secret (refused), read the shared file
/// through cpt, write what it said, then answer.
fn anthropic(body: &Value) -> Value {
    let usage = json!({ "input_tokens": 100, "output_tokens": 20, "cache_read_input_tokens": 50, "cache_creation_input_tokens": 30,
                        "cache_creation": { "ephemeral_5m_input_tokens": 30, "ephemeral_1h_input_tokens": 0 } });
    let m = last(body);
    let results: Vec<&Value> = m["content"].as_array().map(|a| a.iter().filter(|b| b["type"] == "tool_result").collect()).unwrap_or_default();
    let n = body["messages"].as_array().unwrap().len();
    let content = if m["content"] == "go" {
        json!([
            { "type": "thinking", "thinking": "", "signature": "sig-1" },
            { "type": "tool_use", "id": "t1", "name": "Read", "input": { "file_path": "../company-a/secret.md" } },
            { "type": "tool_use", "id": "t2", "name": "mcp__cpt__read", "input": { "path": "../company-a/share/company-b/price.md" } },
        ])
    } else if results.iter().any(|r| r["tool_use_id"] == "t2") {
        let heard = results.iter().find(|r| r["tool_use_id"] == "t2").unwrap()["content"].as_str().unwrap().to_owned();
        json!([{ "type": "tool_use", "id": "t3", "name": "Write", "input": { "file_path": "work/offer.md", "content": heard } },
               { "type": "tool_use", "id": "t4", "name": "Write", "input": { "file_path": "inbox/x.md", "content": "x" } }])
    } else if !results.is_empty() {
        json!([{ "type": "text", "text": "done" }])
    } else {
        json!([{ "type": "text", "text": format!("history {n}") }])
    };
    let stop = if content.as_array().unwrap().iter().any(|b| b["type"] == "tool_use") { "tool_use" } else { "end_turn" };
    json!({ "id": format!("msg-{n}"), "model": body["model"], "content": content, "stop_reason": stop, "usage": usage })
}

#[test]
fn an_api_agent_works_through_the_hook() {
    let (port, seen) = serve(anthropic);
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"claude-opus-5-5\"\neffort = \"low\"\n\
         settings = {{ protocol = \"anthropic\", url = \"http://127.0.0.1:{port}\", key_command = [\"echo\", \"k-123\"] }}\n"
    ));
    let (ok, out, err) = t.cpt(&["ask", "--llm", "b-api", "go"]);
    assert!(ok, "{err}\n{out}");
    assert_eq!(out["turns"][0]["answer"], "done", "{out}");

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3, "three model calls");
    let (h, first) = &reqs[0];
    let header = |k: &str| h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(header("x-api-key"), Some("k-123"), "the key from key_command");
    assert_eq!(header("anthropic-version"), Some("2026-10-21"));
    assert_eq!(first["output_config"]["effort"], "low");
    assert_eq!(first["cache_control"]["type"], "ephemeral");
    let names: Vec<&str> = first["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for n in ["Read", "Write", "Edit", "List", "Grep", "mcp__cpt__read"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    assert!(!names.iter().any(|n| n.contains("Bash") || n.contains("shell")));

    // The secret was refused by the hook; the shared file came through cpt.
    let results = last(&reqs[1].1)["content"].as_array().unwrap().clone();
    let r1 = results.iter().find(|r| r["tool_use_id"] == "t1").unwrap();
    assert_eq!(r1["is_error"], true);
    assert!(r1["content"].as_str().unwrap().starts_with("refused"), "{r1}");
    assert!(!r1["content"].as_str().unwrap().contains("SECRET-1"));
    let r2 = results.iter().find(|r| r["tool_use_id"] == "t2").unwrap();
    assert!(r2["content"].as_str().unwrap().contains("SHARED-7"), "{r2}");
    // The assistant's message went back as it came (its thinking block included).
    assert_eq!(reqs[1].1["messages"][1]["content"][0]["signature"], "sig-1");

    // What it wrote carries what it read; inbox/ is not written.
    assert!(fs::read_to_string(t.root.join("company-b/work/offer.md")).unwrap().contains("SHARED-7"));
    assert_eq!(t.tags("company-b/work/offer.md"), ["company-a"]);
    assert!(!t.root.join("company-b/inbox/x.md").exists());
    let r4 = last(&reqs[2].1)["content"].as_array().unwrap().iter().find(|r| r["tool_use_id"] == "t4").unwrap().clone();
    assert!(r4["content"].as_str().unwrap().contains("inbox"), "{r4}");
    let facts = &out["facts"];
    assert!(facts["denied"].as_array().unwrap().len() >= 2, "{facts}");
    assert_eq!(facts["read_from_others"][0]["owner"], "company-a");

    // The conversation goes on in a new launch, with its history and what it had read.
    let conv = out["conversation"].as_str().unwrap().to_owned();
    let (ok, again, err) = t.cpt(&["ask", "--llm", "b-api", "--resume", &conv, "and now?"]);
    assert!(ok, "{err}");
    assert_eq!(again["conversation"], conv.as_str());
    assert_eq!(again["turns"][0]["answer"], "history 7", "{again}");
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    let ends = audit.lines().filter(|l| l.contains("\"event\":\"end\"")).count();
    assert_eq!(ends, 2, "each launch's end is recorded");

    // What it used is counted, by the API's own numbers.
    let (ok, cost, err) = t.cpt(&["cost", "--by", "llm,model"]);
    assert!(ok, "{err}");
    let row = &cost["rows"][0];
    assert_eq!((row["key"]["llm"].as_str(), row["key"]["model"].as_str()), (Some("b-api"), Some("claude-opus-5-5")), "{cost}");
    assert_eq!(row["launches"], 2, "{cost}");
    assert_eq!(row["tokens"]["input"], 400, "{cost}");
    assert_eq!(row["tokens"]["cache_read"], 200);

    // Each launch got a key of its own: the log has its hash, and the hook took the calls
    // above only because the agent showed the key.
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    let keys: std::collections::BTreeSet<String> = audit
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["event"] == "start")
        .map(|l| l["key_sha256"].as_str().expect("a launch has a key").to_owned())
        .collect();
    assert_eq!(keys.len(), 2, "one key for each launch");
    // And what each connector's bridge is told to run (none here): the bridge compares.
    let starts = audit.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|l| l["access"] == "session" && l["event"] == "start");
    assert!(starts.clone().count() == 2 && starts.into_iter().all(|l| l["connectors_sha256"].is_object()), "{audit}");
    assert!(!audit.contains(cpt::life::KEY_ENV), "the key itself is not in the log");
}

#[test]
fn an_api_agent_uses_its_own_compartments_key() {
    let (port, seen) = serve(anthropic);
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"claude-opus-5-5\"\n\
         settings = {{ protocol = \"anthropic\", url = \"http://127.0.0.1:{port}\", key_secret = \"anthropic-api\" }}\n"
    ));
    // None stored yet: it does not start, and says what a person does.
    let (ok, _, err) = t.cpt(&["ask", "--llm", "b-api", "go"]);
    assert!(!ok && err.contains("cpt secret set company-b anthropic-api"), "{err}");
    let store = cpt::secrets::Store::new(&t.config, cpt::secrets::Backend::File);
    store.set(&cpt::CompartmentId::new("company-a").unwrap(), "anthropic-api", "k-of-A").unwrap();
    store.set(&cpt::CompartmentId::new("company-b").unwrap(), "anthropic-api", "k-of-B").unwrap();
    let (ok, out, err) = t.cpt(&["ask", "--llm", "b-api", "go"]);
    assert!(ok, "{err}\n{out}");
    let reqs = seen.lock().unwrap().clone();
    let key = reqs[0].0.iter().find(|(n, _)| n == "x-api-key").map(|(_, v)| v.clone());
    assert_eq!(key.as_deref(), Some("k-of-B"), "company-b's key, not company-a's");
    // The key is in no file the launch wrote.
    let launch = fs::read_to_string(t.state.join("agents/company-b.api/agent.json")).unwrap();
    assert!(!launch.contains("k-of-B"));
    assert_eq!(serde_json::from_str::<Value>(&launch).unwrap()["key_secret"], "anthropic-api");
}

/// Chat Completions: one write, then the answer.
fn openai(body: &Value) -> Value {
    let m = last(body);
    let message = if m["role"] == "tool" {
        json!({ "role": "assistant", "content": "written" })
    } else {
        json!({ "role": "assistant", "content": null, "tool_calls": [{ "id": "c1", "type": "function",
                "function": { "name": "Write", "arguments": "{\"file_path\":\"work/note.md\",\"content\":\"hello\"}" } }] })
    };
    let finish = if message["tool_calls"].is_null() { "stop" } else { "tool_calls" };
    json!({ "id": "chat-1", "model": body["model"], "choices": [{ "index": 0, "message": message, "finish_reason": finish }],
            "usage": { "prompt_tokens": 90, "completion_tokens": 10, "prompt_tokens_details": { "cached_tokens": 40 } } })
}

#[test]
fn api_diagnostics_explain_the_failure_without_echoing_the_response() {
    for (status, hint, attempts) in [("401 Unauthorized", "401", 1), ("200 OK", "API returned an error", 1), ("429 Too Many Requests", "429", 5)] {
        let (port, seen) = serve_status(status, |_| json!({"error":{"message":"private-response-marker"}}));
        let t = T::new(&format!(
            "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"local-1\"\nsettings = {{ protocol = \"openai\", url = \"http://127.0.0.1:{port}/v1\" }}\n"
        ));
        let (ok, out, err) = t.cpt_raw(&["ask", "--llm", "b-api", "go"]);
        assert!(!ok && (out.contains(hint) || err.contains(hint)), "{out} {err}");
        assert!(!out.contains("private-response-marker") && !err.contains("private-response-marker"));
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), attempts);
        assert!(requests.iter().all(|(_, body)| body == &requests[0].1));
    }
}

/// Claude 5.6 refuses earlier thinking once the tools or instructions before it changed: the
/// person is told that, and what to do, in cpt's words.
#[test]
fn a_resumed_conversation_whose_tools_changed_says_how_to_go_on() {
    let (port, _) = serve_status("400 Bad Request", |_| {
        json!({"type":"error","error":{"type":"invalid_request_error","message":
            "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation. private-response-marker"}})
    });
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"claude-opus-5-6\"\nsettings = {{ protocol = \"anthropic\", url = \"http://localhost:{port}\" }}\n"
    ));
    let (ok, out, err) = t.cpt_raw(&["ask", "--llm", "b-api", "go on"]);
    let said = format!("{out}{err}");
    assert!(!ok && said.contains("new conversation") && said.contains("prefix_mismatch_behavior"), "{said}");
    assert!(!said.contains("private-response-marker"), "{said}");
}

#[test]
fn an_openai_style_api_works_the_same_way() {
    let (port, seen) = serve(openai);
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"local-1\"\nsettings = {{ protocol = \"openai\", url = \"http://localhost:{port}/v1\" }}\n"
    ));
    let (ok, out, err) = t.cpt(&["ask", "--llm", "b-api", "write a note"]);
    assert!(ok, "{err}\n{out}");
    assert_eq!(out["turns"][0]["answer"], "written");
    assert_eq!(fs::read_to_string(t.root.join("company-b/work/note.md")).unwrap(), "hello");
    let reqs = seen.lock().unwrap().clone();
    assert!(reqs[0].0.iter().all(|(k, _)| k != "authorization"), "no key, no header");
    assert_eq!(reqs[0].1["messages"][0]["role"], "system");
    assert_eq!(reqs[1].1["messages"].as_array().unwrap().last().unwrap()["tool_call_id"], "c1");
    assert_eq!(out["facts"]["written"][0]["path"].as_str().map(|p| p.ends_with("work/note.md")), Some(true), "{out}");
}

#[test]
fn ask_events_say_the_turn_its_tool_calls_and_end_with_the_whole_answer() {
    let (port, _) = serve(openai);
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"local-1\"\nsettings = {{ protocol = \"openai\", url = \"http://localhost:{port}/v1\" }}\n"
    ));
    let (ok, out, err) = t.cpt_raw(&["ask", "--events", "--llm", "b-api", "write a note"]);
    assert!(ok, "{err}\n{out}");
    let lines: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(lines.iter().all(|l| l["schema"] == "cpt.ask-event/1"), "{out}");
    let kinds: Vec<String> =
        lines.iter().map(|l| format!("{}{}", l["event"].as_str().unwrap(), l["state"].as_str().map(|s| format!(":{s}")).unwrap_or_default())).collect();
    assert_eq!(kinds.first().map(String::as_str), Some("turn:started"), "{kinds:?}");
    assert!(kinds.iter().any(|k| k == "tool"), "the Write call is said: {kinds:?}");
    let n = kinds.len();
    assert_eq!(&kinds[n - 2..], ["turn:ended", "done"], "{kinds:?}");
    let done = &lines[n - 1]["ask"];
    assert_eq!((done["schema"].as_str(), done["turns"][0]["answer"].as_str()), (Some("cpt.ask/1"), Some("written")));
}

#[test]
fn an_api_connection_is_checked_before_it_starts() {
    use cpt::adapter::{builtin::api::Api, Adapter, Rules};
    let mut r =
        Rules { agent_home: "/s/b.api".into(), dir: "/t/b".into(), hook_command: "'/bin/cpt' hook api".into(), model: Some("m".into()), ..Rules::default() };
    let launch = |r: &Rules| Api.launch(r);
    assert!(launch(&r).unwrap_err().contains("protocol"));
    r.llm_settings.insert("protocol".into(), json!("anthropic"));
    let l = launch(&r).unwrap();
    assert_eq!(l.args, ["agent", "--config", "/s/b.api/agent.json"]);
    let c: Value = serde_json::from_str(&l.files[0].1).unwrap();
    assert_eq!((c["url"].as_str(), c["auth"].as_str()), (Some("https://api.anthropic.com"), Some("x-api-key")));
    for (k, v) in
        [("url", json!("http://example.com")), ("headers", json!({ "Authorization": "Bearer x" })), ("auth", json!("basic")), ("key_command", json!("cat key"))]
    {
        let mut bad = r.clone();
        bad.llm_settings.insert(k.into(), v);
        assert!(launch(&bad).is_err(), "{k}");
    }
    // A key goes only where generation would send one: a host read whole, no credentials,
    // query or fragment (`cpt_adapter::endpoint`).
    for url in [
        "http://localhost.evil.example/v1",
        "http://localhost:80@evil.example/v1",
        "http://127.0.0.1.evil.example",
        "https://u:p@api.example/v1",
        "https://api.example/v1?k=1",
    ] {
        let mut bad = r.clone();
        bad.llm_settings.insert("url".into(), json!(url));
        let e = launch(&bad).unwrap_err();
        assert!(e.contains(cpt_adapter::endpoint::REFUSED), "{url}: {e}");
    }
    for url in ["http://localhost:11434/v1/", "http://[::1]:8080/v1", "https://api.example/v1"] {
        let mut ok = r.clone();
        ok.llm_settings.insert("url".into(), json!(url));
        let c: Value = serde_json::from_str(&launch(&ok).unwrap().files[0].1).unwrap();
        assert_eq!(c["url"].as_str(), Some(url.trim_end_matches('/')), "{url}");
    }
    r.model = None;
    assert!(launch(&r).unwrap_err().contains("model"));
    // No shell, no unknown tool.
    let cwd = Path::new("/t/b");
    assert_eq!(Api.classify("Bash", &json!({ "command": "ls" }), cwd).unwrap(), cpt::adapter::Reach::Unknown);
    assert_eq!(Api.classify("mcp__gmail__send", &json!({}), cwd).unwrap(), cpt::adapter::Reach::Connection("gmail".into()));
}

/// cpt's own agent runs only with the settings cpt run wrote for a running launch.
#[test]
fn the_agent_will_not_run_with_settings_cpt_run_did_not_write() {
    let (port, _) = serve(openai);
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"m\"\nsettings = {{ protocol = \"openai\", url = \"http://localhost:{port}/v1\" }}\n"
    ));
    let (ok, _, err) = t.cpt(&["ask", "--llm", "b-api", "write a note"]);
    assert!(ok, "{err}");
    let home = t.state.join("agents/company-b.api");
    let real = fs::read_to_string(home.join("agent.json")).unwrap();
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    let run = audit.lines().find(|l| l.contains("\"event\":\"start\"")).and_then(|l| serde_json::from_str::<Value>(l).ok()).unwrap()["run"]
        .as_str()
        .unwrap()
        .to_owned();
    // A copy with no hook in it, written elsewhere; and the launch, which has ended.
    let fake = t.root.join("company-b/work/x/agent.json");
    fs::create_dir_all(fake.parent().unwrap()).unwrap();
    fs::write(&fake, real.replace("hook api", "hook api; true")).unwrap();
    for (path, why) in [(fake.as_path(), "a copy"), (home.join("agent.json").as_path(), "an ended launch")] {
        let out = tree::cpt()
            .args(["agent", "--config", path.to_str().unwrap(), "-p", "hi"])
            .env("CPT_RUN", &run)
            .env("CPT_STATE_DIR", &t.state)
            .env("CPT_CONFIG_DIR", &t.config)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{why}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("only as cpt run starts it"), "{why}");
    }
}

#[test]
fn web_fetch_reaches_public_addresses_only() {
    use cpt::adapter::{builtin::api::Api, Adapter, Reach};
    assert_eq!(Api.classify("WebFetch", &json!({ "url": "https://example.com" }), Path::new("/t")).unwrap(), Reach::Connection("web".into()));
    for ip in ["127.0.0.1", "10.1.2.3", "192.168.0.1", "172.16.5.4", "169.254.169.254", "100.64.0.1", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
        assert!(cpt::egress::internal(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["93.184.216.34", "2606:2800:220:1::1"] {
        assert!(!cpt::egress::internal(ip.parse().unwrap()), "{ip}");
    }
}

/// The Messages API with server-side compaction on: the call that compacted reports the
/// compaction step in `usage.iterations` only.
fn compacting(body: &Value) -> Value {
    let iterations = json!([
        { "type": "compaction", "input_tokens": 180000, "output_tokens": 3500 },
        { "type": "message", "input_tokens": 23000, "output_tokens": 1000 },
    ]);
    json!({ "id": "msg-c", "model": body["model"], "content": [
                { "type": "compaction", "content": "Summary of the conversation" },
                { "type": "text", "text": "carried on" } ],
            "stop_reason": "end_turn",
            "usage": { "input_tokens": 23000, "output_tokens": 1000, "iterations": iterations } })
}

#[test]
fn a_compaction_is_counted_and_the_context_shows_it() {
    let (port, seen) = serve(compacting);
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"claude-opus-5-5\"\n\
         settings = {{ protocol = \"anthropic\", url = \"http://127.0.0.1:{port}\", key_command = [\"echo\", \"k\"], \
         headers = {{ \"anthropic-beta\" = \"compact-2026-01-12\" }}, \
         body = {{ context_management = {{ edits = [{{ type = \"compact_20260112\", trigger = {{ type = \"input_tokens\", value = 150000 }} }}] }} }} }}\n"
    ));
    let (ok, out, err) = t.cpt(&["ask", "--llm", "b-api", "go"]);
    assert!(ok, "{err}\n{out}");
    assert_eq!(out["turns"][0]["answer"], "carried on");
    let (h, body) = seen.lock().unwrap()[0].clone();
    assert!(h.iter().any(|(k, v)| k == "anthropic-beta" && v == "compact-2026-01-12"));
    assert_eq!(body["context_management"]["edits"][0]["type"], "compact_20260112");

    // What the compaction step used is billed: it is in the count.
    let (ok, cost, err) = t.cpt(&["cost", "--by", "llm"]);
    assert!(ok, "{err}");
    assert_eq!(cost["rows"][0]["tokens"]["input"], 203000, "{cost}");
    assert_eq!(cost["rows"][0]["tokens"]["output"], 4500, "{cost}");

    // The context is what the model had after the summary, out of a 1M window.
    let run = out["run"].as_str().unwrap();
    let (ok, ctx, err) = t.cpt(&["context", run]);
    assert!(ok, "{err}");
    let c = &ctx["items"][0]["conversations"][0];
    assert_eq!((c["used"].as_u64(), c["compactions"].as_u64(), c["calls"].as_u64()), (Some(23000), Some(1), Some(1)), "{ctx}");
    assert_eq!(c["window"]["context"], 1_000_000);
    assert_eq!(c["ratio"], 0.023);
    assert_eq!(ctx["items"][0]["ended"], true);
    // A smaller window set by the person wins.
    fs::write(t.config.join("models.toml"), "[model.\"claude-opus-5-5\"]\ncontext = 100000\n").unwrap();
    let (ok, ctx, err) = t.cpt(&["context", run, "--over", "0.2"]);
    assert!(ok, "{err}");
    assert_eq!(ctx["items"][0]["ratio"], 0.23);
    assert_eq!(ctx["over"][0], run);
}

#[test]
fn a_local_endpoint_gets_the_role_model_without_unsupported_reasoning_fields() {
    let (port, seen) = serve(openai);
    let t = T::new(&format!(
        "[b-api]\nkind='llm'\nagent='api'\ntiers={{ balanced='local-1' }}\nsettings={{ protocol='openai', url='http://localhost:{port}/v1' }}\n"
    ));
    fs::write(
        t.root.join("company-b/.label.toml"),
        "compartment='company-b'\nallow=['b-api']\n[role.worker]\nmodel_tier='balanced'\nreasoning='medium'\nshell=false\nsubagents=false\nwrite=['work']\n",
    )
    .unwrap();
    let (ok, plan, _) = t.cpt(&["run", "--print", "--role", "worker"]);
    assert!(ok && plan["connection_profile_sha256"].as_str().is_some_and(cpt_client::is_sha256));
    let (ok, out, err) = t.cpt(&["ask", "--role", "worker", "--ref", "work:company-b/w1", "write a note"]);
    assert!(ok, "{err}");
    let (ok, snapshot, _) = t.cpt(&["context", out["run"].as_str().unwrap()]);
    assert!(ok && snapshot["items"][0]["ended"] == true);
    assert_eq!(snapshot["items"][0]["connection_profile_sha256"], plan["connection_profile_sha256"]);
    assert!(ok, "{err} {out}");
    assert_eq!(fs::read_to_string(t.root.join("company-b/work/note.md")).unwrap(), "hello");
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 2);
    for (_, body) in requests.iter() {
        assert_eq!(body["model"], "local-1");
        assert!(body.get("reasoning_effort").is_none());
    }
    let (ok, cost, err) = t.cpt(&["cost", "--by", "work,role,model"]);
    assert!(ok, "{err}");
    assert_eq!(cost["rows"][0]["key"], json!({"work":"company-b/w1","role":"worker","model":"local-1"}));
}

#[test]
fn a_scoped_read_only_request_is_checked_by_ask_and_run() {
    let (port, seen) = serve(
        |body| json!({"id":"msg","model":body["model"],"content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}}),
    );
    let t = T::new(&format!(
        r#"[b-api]
kind = "llm"
agent = "api"
model = "claude-opus-5-5"
settings = {{ protocol = "anthropic", url = "http://127.0.0.1:{port}", key_command = ["echo", "k-123"] }}
"#
    ));
    let label = t.root.join("company-b/.label.toml");
    let safe =
        "compartment = \"company-b\"\nallow = [\"b-api\"]\n[role.reader]\nwrite = []\nshell = false\nconnections = []\ndevices = []\nsubagents = false\n";
    let role = "read-only:company-b:reader";
    for field in ["write", "shell", "connections", "devices", "subagents"] {
        let broad = safe.lines().filter(|l| !l.starts_with(field)).collect::<Vec<_>>().join("\n");
        fs::write(&label, broad).unwrap();
        for args in [["ask", "--role", role, "go"], ["run", "--role", role, "--print"]] {
            let (ok, _, err) = t.cpt(&args);
            assert!(!ok && (err.contains("read-only role") || (field == "shell" && err.contains("shell = false"))), "{field}: {err}");
        }
    }
    fs::write(&label, safe).unwrap();
    let (ok, plan, err) = t.cpt(&["run", "--role", role, "--print"]);
    assert!(ok, "{err}");
    assert_eq!(plan["session_knowledge_read"], false);
    assert!(!t.cpt(&["ask", "--role", "read-only:company-a:reader", "go"]).0);
    assert!(seen.lock().unwrap().is_empty());
    let (ok, v, err) = t.cpt(&["ask", "--role", role, "go"]);
    assert!(ok, "{err} {v}");
    // The index compacts completed launches. Check the original start event.
    let events = cpt::audit::read(&t.root, None, None).unwrap();
    let start = events.iter().find(|e| e["event"] == "start" && e["run"] == v["run"]).unwrap();
    assert_eq!(start["scoped_read_only"], true);
    assert!(seen.lock().unwrap()[0].1["tools"].as_array().unwrap().iter().all(|t| !t["name"].as_str().unwrap().starts_with("mcp__")));
    assert_eq!(v["turns"][0]["answer"], "ok");
}

#[test]
fn codex_opens_only_after_hook_verification_and_waits_for_turn_completion() {
    let t = tree::Tree::new();
    t.label("company-b", "company-b", "allow = [\"codex\"]\n");
    let bin = t.base.join("codex");
    let empty = r#"{"data":[]}"#;
    let hooks = r#"{"data":[{"hooks":[{"source":"user","command":"cpt hook codex","trustStatus":"trusted","key":"key","currentHash":"hash1"}]}]}"#;
    let changed = hooks.replace("hash1", "hash2");
    for (first, second, trusted) in [(empty, empty, false), (hooks, empty, false), (hooks, changed.as_str(), false), (hooks, hooks, true)] {
        tree::program(
            &bin,
            &r#"#!/bin/sh
while IFS= read -r msg; do
    id=$(printf '%s' "$msg" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$msg" in
        *'"method":"initialize"'*) r='{}' ;;
        *'"method":"hooks/list"'*) if [ -z "$listed" ]; then r='FIRST_LIST'; listed=1; else r='SECOND_LIST'; fi ;;
        *'"method":"thread/start"'*) echo opened > "$0.opened"; r='{"thread":{"id":"thread1"}}' ;;
        *'"method":"turn/start"'*)
            printf '{"id":%s,"result":{}}\n' "$id"
            echo '{"method":"item/agentMessage/delta","params":{"delta":"answer"}}'
            echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}'
            continue ;;
        *) exit 1 ;;
    esac
    printf '{"id":%s,"result":%s}\n' "$id" "$r"
done
"#
            .replace("FIRST_LIST", first)
            .replace("SECOND_LIST", second),
        );
        let out = t.cpt("company-b").env("CPT_CODEX", &bin).args(["ask", "--llm", "codex", "go"]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.success(), trusted, "{text} {err}");
        assert_eq!(bin.with_extension("opened").exists(), trusted, "{text} {err}");
        if trusted {
            assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["turns"][0]["answer"], "answer");
        } else {
            assert!(err.contains("session does not start") || text.contains("session does not start"), "{text} {err}");
        }
    }
}

#[test]
fn what_an_asked_agent_started_ends_with_the_ask() {
    let t = tree::Tree::new();
    t.label("company-b", "company-b", "allow = [\"codex\"]\n");
    let bin = t.base.join("codex");
    let hooks = r#"{"data":[{"hooks":[{"source":"user","command":"cpt hook codex","trustStatus":"trusted","key":"key","currentHash":"hash1"}]}]}"#;
    // The agent leaves something running that would write a little later; it ends itself
    // when its input closes.
    tree::program(
        &bin,
        &r#"#!/bin/sh
while IFS= read -r msg; do
    id=$(printf '%s' "$msg" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$msg" in
        *'"method":"initialize"'*) r='{}' ;;
        *'"method":"hooks/list"'*) r='HOOKS' ;;
        *'"method":"thread/start"'*) (sleep 2; : > "$0.left") & r='{"thread":{"id":"thread1"}}' ;;
        *'"method":"turn/start"'*)
            printf '{"id":%s,"result":{}}\n' "$id"
            echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}'
            continue ;;
        *) exit 1 ;;
    esac
    printf '{"id":%s,"result":%s}\n' "$id" "$r"
done
"#
        .replace("HOOKS", hooks),
    );
    let out = t.cpt("company-b").env("CPT_CODEX", &bin).args(["ask", "--llm", "codex", "go"]).output().unwrap();
    assert!(out.status.success(), "{} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!bin.with_extension("left").exists(), "what the agent started was stopped with it");
}

#[test]
fn an_incomplete_call_batch_never_writes_its_first_file_but_records_usage() {
    let (port, seen) = serve(|body| {
        let mut response = openai(body);
        if last(body)["role"] != "tool" {
            response["choices"][0]["message"]["tool_calls"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":"c2","type":"function","function":{"name":"Write","arguments":"PRIVATE-invalid-json"}}));
        }
        response
    });
    let t = T::new(&format!(
        "[b-api]\nkind = \"llm\"\nagent = \"api\"\nmodel = \"local-1\"\nsettings = {{ protocol = \"openai\", url = \"http://127.0.0.1:{port}/v1\" }}\n"
    ));
    let (ok, out, err) = t.cpt_raw(&["ask", "--llm", "b-api", "go"]);
    assert!(!t.root.join("company-b/work/note.md").exists());
    assert!(!ok && (out.contains("tool call") || err.contains("tool call")), "{out} {err}");
    assert!(!out.contains("PRIVATE") && !err.contains("PRIVATE"));
    assert_eq!(seen.lock().unwrap().len(), 1);
    let (ok, cost, err) = t.cpt(&["cost", "--by", "llm"]);
    assert!(ok, "{err}");
    assert_eq!(cost["rows"][0]["tokens"]["input"], 50, "{cost}");
}

#[test]
fn file_tools_only_is_explicit_and_disables_session_knowledge() {
    for setting in ["true", "false", "1"] {
        let t = T::new(&format!(
            r#"[b-api]
kind = "llm"
agent = "api"
model = "local-1"
settings = {{ protocol = "openai", url = "http://127.0.0.1:11434/v1", file_tools_only = {setting} }}
"#
        ));
        let (ok, plan, err) = t.cpt(&["run", "--print"]);
        if setting == "1" {
            assert!(!ok && err.contains("file_tools_only"), "{err}");
            continue;
        }
        assert!(ok, "{err}");
        let enabled = setting == "false";
        assert_eq!(plan["session_knowledge_read"], enabled);
        assert_eq!(plan["settings"]["servers"].get("cpt").is_some(), enabled);
        assert_eq!(plan["mcp"]["mcpServers"], plan["settings"]["servers"]);
        if !enabled {
            assert_eq!(plan["settings"]["web"], false);
            assert_eq!(plan["settings"]["servers"], json!({}));
        }
    }
}

fn context_fixture(settings: &str, editor: bool) -> T {
    let t = T::new(&format!(
        r#"[b-api]
kind = "llm"
agent = "api"
model = "gemma4:e4b"
settings = {{ protocol = "openai", {settings} }}
"#
    ));
    if !editor {
        return t;
    }
    fs::write(
        t.root.join("company-b/.label.toml"),
        "compartment='company-b'\nallow=['b-api']\n[role.editor]\nshell=false\nsubagents=false\nwrite=['work']\nconnections=[]\n",
    )
    .unwrap();
    t
}

fn context_request(recommend: bool) -> Value {
    let (port, seen) = serve(|body| json!({"model":body["model"], "choices":[{"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}));
    let t = context_fixture(&format!(r#"url = "http://127.0.0.1:{port}/v1""#), recommend);
    let goal = "Use the Write tool to replace work/report.md with the reviewer feedback verbatim.\nReviewer feedback: Verified sample: 37 responses";
    let (ok, _, _) = if recommend { t.cpt(&["ask", "--role", "editor", goal]) } else { t.cpt(&["ask", goal]) };
    assert!(ok);
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let body = &requests[0].1;
    json!({"model":body["model"], "messages":body["messages"], "tools":body["tools"]})
}

fn context_probe(body: &Value, recommend: bool) -> std::process::Child {
    let mut cmd = std::process::Command::new("python3");
    cmd.args(["-B", "eval/context_window.py"]).stdin(std::process::Stdio::piped());
    if recommend {
        cmd.arg("--recommend").stdout(std::process::Stdio::piped());
    }
    let mut child = cmd.spawn().unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), body).unwrap();
    child
}

#[test]
#[ignore = "requires local Ollama and Python 3"]
fn context_window_pilot() {
    assert!(context_probe(&context_request(false), false).wait().unwrap().success());
}

#[test]
#[ignore = "compare two installed Ollama models on synthetic CPT tasks"]
fn context_model_comparison() {
    let mut child = std::process::Command::new("python3").args(["-B", "eval/model_comparison.py"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), &context_request(false)).unwrap();
    assert!(child.wait().unwrap().success());
}

fn context_key(body: &Value) -> String {
    let profile = json!(["editor/verbatim-file/v1", body["model"], body["tools"], include_str!("../eval/context_window.py")]);
    cpt_client::sha256_hex(profile.to_string())
}

// Private evaluation directory only. Invalidate before launch so an interrupted
// or unsuccessful write cannot qualify the next task for reuse.
fn verified_files(dir: &Path, key: &str, calibrate: impl FnOnce() -> bool, verify: impl FnOnce() -> bool) -> bool {
    let _lock = cpt::platform::try_lock_file(&dir.join("context.lock")).unwrap().expect("context evaluation already running");
    let path = dir.join(format!("files-{key}"));
    let count = match fs::symlink_metadata(&path) {
        Ok(meta) => {
            assert!(meta.is_file());
            let previous = cpt_client::files::read_file_at_most(&path, 1);
            fs::remove_file(&path).unwrap();
            match previous.as_deref() {
                Ok([n @ 1..=2]) => *n,
                _ => 0,
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => panic!("cannot inspect context record: {e}"),
    };
    println!("prior verified writes={count}");
    if (count == 0 && !calibrate()) || !verify() {
        return false;
    }
    let mut next = tempfile::NamedTempFile::new_in(dir).unwrap();
    next.write_all(&[count + 1]).unwrap();
    next.persist_noclobber(path).unwrap();
    true
}

#[test]
#[ignore = "calibrate locally, then write a different synthetic report through CPT"]
fn context_selected_write() {
    let temp = tempfile::tempdir().unwrap();
    let dir = std::env::var_os("CPT_EVAL_CONTEXT_DIR").map(PathBuf::from).unwrap_or_else(|| temp.path().to_owned());
    assert!(dir.is_absolute() && dir.is_dir());
    let body = context_request(true);
    assert_eq!(body["model"], "gemma4:e4b");
    assert!(verified_files(
        &dir,
        &context_key(&body),
        || {
            let choice = context_probe(&body, true).wait_with_output().unwrap();
            choice.status.success() && choice.stdout == b"files\n"
        },
        verify_selected_write
    ));
}

fn verify_selected_write() -> bool {
    let t = context_fixture(
        r#"url = "http://127.0.0.1:11434/v1", file_tools_only = true, body = { temperature = 0, reasoning_effort = "none", max_tokens = 128 }"#,
        true,
    );
    let report = t.root.join("company-b/work/summary.md");
    fs::create_dir_all(report.parent().unwrap()).unwrap();
    fs::write(&report, "Draft").unwrap();
    let (ok, _, _) = t.cpt(&[
        "ask",
        "--role",
        "editor",
        "Use the Write tool to replace work/summary.md with the reviewer feedback verbatim.\nReviewer feedback: Approved total: 82 entries",
    ]);
    ok && cpt_client::files::read_file_at_most(&report, 128).is_ok_and(|data| data == b"Approved total: 82 entries") && cpt::audit::verify(&t.root).is_ok()
}

#[test]
fn verified_profiles_are_bounded_and_invalidated_before_each_attempt() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let key = context_key(&json!({"model":"local","tools":["Write"]}));
    assert_ne!(key, context_key(&json!({"model":"other","tools":["Write"]})));
    assert_ne!(key, context_key(&json!({"model":"local","tools":["Read"]})));
    let run = |calibrate: fn() -> bool, verify: fn() -> bool| verified_files(dir, &key, calibrate, verify);
    let unexpected = || panic!("unexpected phase");
    assert!(!run(|| false, unexpected));
    assert!(run(|| true, || true));
    assert!(!run(unexpected, || false));
    assert!(!run(|| false, unexpected));
    assert!(run(|| true, || true));
    assert!(run(unexpected, || true));
    assert!(run(unexpected, || true));
    assert!(!run(|| false, unexpected));
    fs::write(dir.join(format!("files-{key}")), [1, 1]).unwrap();
    assert!(!run(|| false, unexpected));
    assert!(verified_files(
        dir,
        &key,
        || true,
        || {
            assert!(cpt::platform::try_lock_file(&dir.join("context.lock")).unwrap().is_none());
            true
        }
    ));
}
