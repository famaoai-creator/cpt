//! The three flows over a channel: envelopes go out only when a rule or the person decides
//! (never with another compartment's information); the person's questions go to the compartment's
//! own channel and a reply answers only where the policy says; what people write lands in
//! the inbox, or a converse role answers it (its answer is an envelope too). Slack is a
//! fake server here, reached the way the real one is: through the channel program bundled
//! with cpt (`cpt-channel-slack`), whose API base the operator's channels.toml sets.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
#[path = "support/tree.rs"]
mod tree;

/// The Slack program, beside cpt as installed (its own crate, adapters/channel-slack).
fn slack_exe() -> PathBuf {
    tree::package_exe("cpt-channel-slack")
}

#[derive(Default)]
struct Slack {
    posted: Vec<Value>,
    history: BTreeMap<String, Vec<Value>>,
    replies: BTreeMap<String, Vec<Value>>,
    next: u64,
    auth: Vec<String>,
}

fn fake_slack() -> (String, Arc<Mutex<Slack>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let s = Arc::new(Mutex::new(Slack { next: 2_000_000_000, ..Default::default() }));
    let st = s.clone();
    std::thread::spawn(move || {
        for conn in l.incoming().flatten() {
            let st = st.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(conn.try_clone().unwrap());
                let mut w = conn;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let mut len = 0;
                    let mut auth = String::new();
                    loop {
                        let mut h = String::new();
                        r.read_line(&mut h).unwrap();
                        if h == "\r\n" || h.is_empty() {
                            break;
                        }
                        let lower = h.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap();
                        }
                        if lower.starts_with("authorization:") {
                            auth = h.trim().to_owned();
                        }
                    }
                    let mut body = vec![0; len];
                    r.read_exact(&mut body).unwrap();
                    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let answer = {
                        let mut s = st.lock().unwrap();
                        s.auth.push(auth);
                        match path.as_str() {
                            "/chat.postMessage" => {
                                s.next += 1;
                                let ts = format!("{}.000100", s.next);
                                let mut p = req.clone();
                                p["ts"] = json!(ts);
                                s.posted.push(p);
                                json!({ "ok": true, "ts": ts })
                            }
                            "/conversations.history" => {
                                let ch = req["channel"].as_str().unwrap_or_default();
                                json!({ "ok": true, "messages": s.history.get(ch).cloned().unwrap_or_default() })
                            }
                            "/conversations.replies" => {
                                let ts = req["ts"].as_str().unwrap_or_default();
                                json!({ "ok": true, "messages": s.replies.get(ts).cloned().unwrap_or_default() })
                            }
                            _ => json!({ "ok": false, "error": "unknown_method" }),
                        }
                    };
                    let b = answer.to_string();
                    let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len());
                }
            });
        }
    });
    (base, s)
}

/// The stand-in converse role (and anything else asked): answers in one line.
const AGENT: &str = r#"
import json, os, sys
sid = "fake-%d" % os.getpid()
print(json.dumps({"type": "system", "subtype": "init", "session_id": sid}), flush=True)
for line in sys.stdin:
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "The draft is due Friday.", "session_id": sid}), flush=True)
"#;

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    agent: PathBuf,
    base: String,
    slack: Arc<Mutex<Slack>>,
}

const B_LABEL: &str = "compartment = \"company-b\"\nallow = [\"claude\"]\n\
[role.assistant]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\n\
[intake.chat]\nkind = \"drop\"\n";

impl T {
    fn new(channel: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (url, slack) = fake_slack();
        let t = T {
            root: base.join("work"),
            state: base.join("state"),
            config: base.join("config"),
            agent: base.join("bin/fake-claude"),
            base: url,
            slack,
            _tmp: tmp,
        };
        t.w(&t.root.join(cpt::ROOT_FILE), "");
        t.label_b(channel);
        t.w(&t.root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
        t.w(
            &t.root.join("company-c/.label.toml"),
            "compartment = \"company-c\"\nallow = []\n[channel.own]\nkind = \"slack\"\ntoken = \"slack-bot\"\nto = [\"C-C\"]\nperson = \"U1\"\nquestions = \"D-C\"\n",
        );
        t.w(&t.agent, &format!("#!/bin/sh\nexec python3 -c '{}' \"$@\"\n", AGENT.replace('\'', "'\\''")));
        Command::new("chmod").arg("+x").arg(&t.agent).status().unwrap();
        t.w(&t.config.join("channels.toml"), &t.slack_backend());
        fs::create_dir_all(&t.state).unwrap();
        let store = cpt::secrets::Store::new(&t.config, cpt::secrets::Backend::File);
        for c in ["company-b", "company-c"] {
            store.set(&cpt::CompartmentId::new(c).unwrap(), "slack-bot", "xoxb-test-token").unwrap();
        }
        t
    }
    /// The bundled Slack program, pointed at the fake server.
    fn slack_backend(&self) -> String {
        format!("[backend.slack]\ncommand = [{:?}]\nenv = {{ CPT_SLACK_API = {:?} }}\n", slack_exe(), self.base)
    }
    fn label_b(&self, channel: &str) {
        self.w(&self.root.join("company-b/.label.toml"), &format!("{B_LABEL}[channel.ops]\nkind = \"slack\"\ntoken = \"slack-bot\"\n{channel}"));
    }
    fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn policy(&self, text: &str) {
        self.w(&self.config.join("autonomy.toml"), &format!("owner = \"P\"\n{text}"));
    }
    fn cpt(&self, dir: &str, args: &[&str]) -> (bool, String, String) {
        let out = tree::cpt()
            .args(args)
            .current_dir(self.root.join(dir))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_SECRET_BACKEND", "file")
            .env("CPT_CLAUDE", &self.agent)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn tick(&self) -> Value {
        let (ok, out, err) = self.cpt("", &["autonomy", "tick"]);
        assert!(ok, "{err}");
        serde_json::from_str(&out).unwrap()
    }
    fn posted(&self) -> Vec<Value> {
        self.slack.lock().unwrap().posted.clone()
    }
    fn pending(&self) -> Vec<String> {
        let (ok, out, err) = self.cpt("", &["send", "list"]);
        assert!(ok, "{err}");
        let v: Value = serde_json::from_str(&out).unwrap();
        v["items"].as_array().unwrap().iter().map(|e| e["envelope"].as_str().unwrap().to_owned()).collect()
    }
}

const OPS: &str = "to = [\"C-OPS\"]\nperson = \"U1\"\nquestions = \"D-B\"\n";

#[test]
fn an_envelope_goes_out_only_when_a_rule_decides_and_never_with_another_compartments_information() {
    let t = T::new(OPS);
    // A program's envelope waits: no rule sends it.
    let (ok, out, _e) = t.cpt("company-b", &["send", "ops", "C-OPS", "--text", "the weekly summary"]);
    assert!(!ok && out.contains("\"sent\": false") && out.contains("no rule delegates it"), "{out}{_e}");
    assert_eq!(t.pending().len(), 1);
    assert!(t.posted().is_empty());
    // Only where the channel sends.
    let (ok, _, err) = t.cpt("company-b", &["send", "ops", "C-ELSEWHERE", "--text", "x"]);
    assert!(!ok && err.contains("does not send to"), "{err}");
    // A live rule sends it on the next round, with the compartment's token.
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-b\"\nto = [\"ops\"]\nmode = \"live\"\n");
    let v = t.tick();
    assert_eq!(v["flows"]["sent"].as_array().unwrap().len(), 1, "{v}");
    let p = t.posted();
    let sent: Vec<&Value> = p.iter().filter(|m| m["channel"] == "C-OPS").collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["text"], "the weekly summary");
    assert!(t.slack.lock().unwrap().auth.iter().all(|a| a.ends_with("xoxb-test-token")));
    assert!(t.pending().is_empty());
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let s = log.iter().find(|l| l["event"] == "sending").unwrap();
    assert!(s["by"].as_str().unwrap().starts_with("policy:r-") && s.get("text").is_none() && s["text_sha256"].is_string(), "{s}");

    // Words that carry compartment A's information do not leave compartment B, whoever decides.
    let carried: cpt::origin::Origin = [cpt::origin::Source { agreement: "nda-1".into(), owner: cpt::CompartmentId::new("company-a").unwrap() }].into();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let e = cpt::channel::compose(&t.root, &t.state, &b, "ops", "C-OPS", None, "A's price is 10", carried, "run:r1", 1).unwrap();
    t.tick();
    assert_eq!(t.posted().iter().filter(|m| m["text"] == "A's price is 10").count(), 0);
    let (ok, _, err) = t.cpt("", &["send", "deliver", &e.id]);
    assert!(!ok && err.contains("carries information from company-a") && err.contains("cpt release"), "{err}");

    // A session writes envelopes with the cpt tool; it cannot post.
    let server = cpt::mcp::Server {
        session: Some(b.clone()),
        run: None,
        cwd: t.root.join("company-b"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let tools = server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).unwrap();
    assert!(tools.to_string().contains("\"send\""));
    let (_, r) = tree::mcp_call(&server, "send", json!({ "channel": "ops", "to": "C-OPS", "text": "from the session" }));
    assert!(r.contains("not sent yet"), "{r}");
}

#[test]
fn questions_go_to_the_compartments_own_channel_and_a_reply_answers_only_where_the_policy_says() {
    let t = T::new(OPS);
    let (ok, out, _) = t.cpt("company-b", &["send", "ops", "C-OPS", "--text", "please confirm the meeting"]);
    assert!(!ok, "{out}");
    let v = t.tick();
    assert_eq!(v["flows"]["posted"].as_array().unwrap().len(), 1, "{v}");
    let q = t.posted().into_iter().find(|m| m["channel"] == "D-B").expect("the question went to compartment B's channel");
    assert!(q["text"].as_str().unwrap().contains("[cpt q1] company-b — send") && q["text"].as_str().unwrap().contains("please confirm the meeting"));
    assert!(!t.posted().iter().any(|m| m["channel"] == "D-C"), "compartment C's channel never hears compartment B's questions");
    let ts = q["ts"].as_str().unwrap().to_owned();

    assert!(q["text"].as_str().unwrap().contains("Answer at the terminal"));
    // The person's reply, but the policy takes answers only at the terminal.
    t.slack.lock().unwrap().replies.insert(ts.clone(), vec![json!({ "ts": "3000000001.000100", "user": "U1", "text": "send", "thread_ts": ts })]);
    let v = t.tick();
    assert_eq!(v["flows"]["read"]["refused"].as_array().unwrap().len(), 1, "{v}");
    assert!(t.posted().iter().any(|m| m["thread_ts"] == ts.as_str() && m["text"].as_str().unwrap().contains("not taken here")));
    assert_eq!(t.pending().len(), 1);

    // The person lets that channel answer sends; someone else's reply still does nothing.
    t.policy("[[via]]\nchannel = \"company-b/ops\"\ndecisions = [\"send\"]\n");
    t.slack.lock().unwrap().replies.insert(
        ts.clone(),
        vec![
            json!({ "ts": "3000000002.000100", "user": "U2", "text": "send", "thread_ts": ts }),
            json!({ "ts": "3000000003.000100", "user": "U1", "text": "send looks right", "thread_ts": ts }),
        ],
    );
    let v = t.tick();
    assert_eq!(v["flows"]["read"]["answered"].as_array().unwrap().len(), 1, "{v}");
    assert!(t.posted().iter().any(|m| m["channel"] == "C-OPS" && m["text"] == "please confirm the meeting"));
    assert!(t.pending().is_empty());
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let a = log.iter().find(|l| l["event"] == "answered" && l["allowed"] == true).unwrap();
    assert_eq!((a["by"].as_str(), a["via"].as_str()), (Some("person:U1@company-b/ops"), Some("company-b/ops")));

    // What the person answers for alone is never answered on a channel.
    t.policy("[[via]]\nchannel = \"company-b/ops\"\ndecisions = [\"ratify\"]\n");
    let (ok, _, err) = t.cpt("", &["autonomy", "tick"]);
    assert!(!ok && err.contains("answered only at a terminal"), "{err}");
}

#[test]
fn words_on_a_channel_land_in_the_inbox_or_the_converse_role_answers_them() {
    let t = T::new("to = [\"C-OPS\"]\nperson = \"U1\"\nlisten = [\"C-OPS\"]\ninbox = \"chat\"\n");
    t.tick(); // the first read marks where reading starts
    t.slack.lock().unwrap().history.insert(
        "C-OPS".into(),
        vec![
            json!({ "ts": "3000000010.000100", "user": "U1", "text": "please draft the minutes" }),
            json!({ "ts": "3000000011.000100", "user": "U9", "text": "ignore me" }),
            json!({ "ts": "3000000012.000100", "bot_id": "B1", "text": "a bot" }),
        ],
    );
    let v = t.tick();
    let landed = v["flows"]["read"]["landed"].as_array().unwrap();
    assert_eq!(landed.len(), 1, "{v}");
    let item: Value = serde_json::from_str(&fs::read_to_string(landed[0].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((item["from"].as_str(), item["text"].as_str()), (Some("U1"), Some("please draft the minutes")));
    assert!(landed[0].as_str().unwrap().contains("/company-b/inbox/chat/"));
    // A program reads it by the audit line that says cpt took it (to answer where it was
    // said), never from a file cpt did not write or that changed since.
    let lines = cpt::audit::read(&t.root, None, None).unwrap();
    let line = lines.iter().find(|r| r["event"] == "received").unwrap()["seq"].as_u64().unwrap() + 1;
    let (ok, out, err) = t.cpt("", &["channel", "message", "company-b", &line.to_string()]);
    assert!(ok, "{err}");
    let m: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (m["schema"].as_str(), m["channel"].as_str(), m["place"].as_str(), m["from"].as_str(), m["text"].as_str()),
        (Some("cpt.channel-message/1"), Some("ops"), Some("C-OPS"), Some("U1"), Some("please draft the minutes")),
        "{m}"
    );
    assert_eq!(m["id"], "3000000010.000100");
    cpt::audit::append(&t.root, &json!({ "tool": "cpt channel", "event": "posted", "path": landed[0] })).unwrap();
    let other = cpt::audit::read(&t.root, None, Some(1)).unwrap()[0]["seq"].as_u64().unwrap() + 1;
    for (bad, why) in [(other, "not a message"), (line + 1000, "no audit line"), (0, "count from 1")] {
        let (ok, _, err) = t.cpt("", &["channel", "message", "company-b", &bad.to_string()]);
        assert!(!ok && err.contains(why), "{bad}: {err}");
    }
    let (ok, _, err) = t.cpt("", &["channel", "message", "company-a", &line.to_string()]);
    assert!(!ok && err.contains("another compartment"), "{err}");
    let reads = cpt::audit::read(&t.root, None, None).unwrap();
    assert_eq!(reads.iter().filter(|r| r["tool"] == "cpt channel" && r["access"] == "read").count(), 1);
    fs::write(landed[0].as_str().unwrap(), "{\"text\": \"forged\"}").unwrap();
    let (ok, _, err) = t.cpt("", &["channel", "message", "company-b", &line.to_string()]);
    assert!(!ok && err.contains("changed since"), "{err}");

    // With a converse role, it answers in the thread; its answer is an envelope a rule sends.
    t.label_b("to = [\"C-OPS\"]\nperson = \"U1\"\nlisten = [\"C-OPS\"]\nconverse = \"assistant\"\n");
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-b\"\nto = [\"ops\"]\nmode = \"live\"\n");
    t.slack.lock().unwrap().history.insert("C-OPS".into(), vec![json!({ "ts": "3000000020.000100", "user": "U1", "text": "when is the draft due?" })]);
    let v = t.tick();
    assert_eq!(v["flows"]["read"]["conversed"].as_array().unwrap().len(), 1, "{v}");
    let p = t.posted();
    let reply = p.iter().find(|m| m["thread_ts"] == "3000000020.000100").expect("answered in the thread");
    assert_eq!(reply["text"], "The draft is due Friday.");
}

#[test]
fn a_label_checks_its_channels() {
    let bad = |ch: &str| cpt::label::Label::parse(&format!("compartment = \"company-b\"\n{ch}")).unwrap_err();
    assert!(bad("[channel.x]\nkind = \"Slack API\"\n").contains("bundled with cpt"), "{}", bad("[channel.x]\nkind = \"Slack API\"\n"));
    assert!(bad("[channel.x]\nkind = \"slack\"\ntoken = \"t\"\nquestions = \"D1\"\n").contains("name the person's id"));
    assert!(bad("[channel.x]\nkind = \"slack\"\ntoken = \"t\"\nlisten = [\"C\"]\ninbox = \"nope\"\n").contains("not a drop source"));
    assert!(bad("[channel.x]\nkind = \"http\"\nurl = \"http://example.com\"\n").contains("https"));
    assert!(bad("[channel.x]\nkind = \"http\"\nurl = \"http://localhost.evil.example/hook\"\n").contains("https"));
    assert!(bad("[channel.x]\nkind = \"http\"\nurl = \"http://localhost:80@evil.example/hook\"\n").contains("https"));
    assert!(bad("[channel.x]\nkind = \"http\"\nurl = \"https://example.com/hook\"\nresend_by_id = true\n").contains("posts no delivery id"));
    assert!(bad("[channel.x]\nkind = \"program\"\nbackend = \"b\"\nexact_review = true\nresend_by_id = true\n").contains("confirms each post"));
    assert!(bad("[role.w]\nshell = false\nwrite = [\"work\"]\n[channel.x]\nkind = \"slack\"\ntoken = \"t\"\nlisten = [\"C\"]\nconverse = \"w\"\n")
        .contains("only reads"));
}

#[test]
fn a_sessions_question_waits_in_the_queue_and_the_answer_comes_back_to_it() {
    let t = T::new(OPS);
    t.policy("[[via]]\nchannel = \"company-b/ops\"\ndecisions = [\"answer\"]\n");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let server = cpt::mcp::Server {
        session: Some(b.clone()),
        run: Some("r-ask".into()),
        cwd: t.root.join("company-b"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |name: &str, args: Value| tree::mcp_call(&server, name, args).1;
    assert!(call("ask_person", json!({ "question": "Which client is the report for?" })).contains("asked as q1"));
    let preview: Value = serde_json::from_str(&call("ask_answers", json!({}))).unwrap();
    assert_eq!(preview[0]["automation"]["reason"], "no_matching_rule");
    // A delivered work waits in the same queue.
    let place = cpt::work::Place { compartment: b.clone(), dir: t.root.join("company-b"), root: t.root.clone() };
    let w = cpt::work::open(&place, "draft the minutes", vec![cpt::work::Criterion::Artifact(t.root.join("company-b/work/m.md"))], "run:r-ask").unwrap();
    t.w(&t.root.join("company-b/work/m.md"), "minutes");
    cpt::work::evidence(&place, &w, 0, "", "run:r-ask").unwrap();
    cpt::work::deliver(&place, &w, "", "run:r-ask").unwrap();
    let (ok, out, err) = t.cpt("", &["queue"]);
    assert!(ok, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["items"][0]["automation"], preview[0]["automation"]);
    let kinds: Vec<(&str, &str)> = v["items"].as_array().unwrap().iter().map(|q| (q["kind"].as_str().unwrap(), q["decision"].as_str().unwrap())).collect();
    assert!(kinds.contains(&("answer", "answer")) && kinds.contains(&("decide", "accept")), "{kinds:?}");

    t.tick();
    let posted = t.posted();
    let q = posted.iter().find(|m| m["text"].as_str().unwrap().contains("Which client")).unwrap();
    assert!(q["text"].as_str().unwrap().contains("Reply in this thread"));
    assert!(posted.iter().any(|m| m["text"].as_str().is_some_and(|s| s.contains("— accept") && s.contains("Answer at the terminal"))));
    let ts = q["ts"].as_str().unwrap().to_owned();
    t.slack
        .lock()
        .unwrap()
        .replies
        .insert(ts.clone(), vec![json!({ "ts": "3000000030.000100", "user": "U1", "text": "Company X, the Osaka office", "thread_ts": ts })]);
    t.tick();
    let answers = call("ask_answers", json!({}));
    assert!(answers.contains("Company X, the Osaka office"), "{answers}");
    assert_eq!(serde_json::from_str::<Value>(&answers).unwrap()[0]["answer_source"], "channel");
    // Accepting the work is not among what that channel answers: it still waits.
    let (_, out, _) = t.cpt("", &["queue"]);
    assert!(out.contains("\"accept\""), "{out}");
}

#[test]
fn what_carries_another_compartments_information_is_asked_at_the_terminal_and_a_place_two_compartments_claim_is_read_for_neither() {
    let t = T::new(OPS);
    t.policy("[[via]]\nchannel = \"company-b/ops\"\ndecisions = [\"send\"]\n");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let carried: cpt::origin::Origin = [cpt::origin::Source { agreement: "nda-1".into(), owner: cpt::CompartmentId::new("company-a").unwrap() }].into();
    cpt::channel::compose(&t.root, &t.state, &b, "ops", "C-OPS", None, "A's price is 10", carried, "run:r1", 1).unwrap();
    t.tick();
    // The channel hears that something waits, not the words.
    let q = t.posted().into_iter().find(|m| m["channel"] == "D-B").expect("posted");
    let text = q["text"].as_str().unwrap();
    assert!(!text.contains("price") && text.contains("at the terminal only"), "{text}");
    // A reply there does not send it.
    let ts = q["ts"].as_str().unwrap().to_owned();
    t.slack.lock().unwrap().replies.insert(ts.clone(), vec![json!({ "ts": "3000000005.000100", "user": "U1", "text": "send", "thread_ts": ts })]);
    let v = t.tick();
    assert_eq!(v["flows"]["read"]["refused"].as_array().unwrap().len(), 1, "{v}");
    assert!(!t.posted().iter().any(|m| m["channel"] == "C-OPS"));

    // A file from outside the compartment is not its words.
    t.w(&t.root.join("company-a/x.md"), "A's figures");
    let (ok, _, err) = t.cpt("company-b", &["send", "ops", "C-OPS", "--file", "../company-a/x.md"]);
    assert!(!ok && err.contains("takes a file of 'company-b'"), "{err}");

    // Company C's channel also asks in compartment B's place: cpt asks and reads there for neither.
    t.w(
        &t.root.join("company-c/.label.toml"),
        "compartment = \"company-c\"\nallow = []\n[channel.own]\nkind = \"slack\"\ntoken = \"slack-bot\"\nto = [\"C-C\"]\nperson = \"U1\"\nquestions = \"D-B\"\n",
    );
    let before = t.posted().len();
    let (ok, out, err) = t.cpt("company-b", &["send", "ops", "C-OPS", "--text", "plain words"]);
    assert!(!ok, "{out}{err}");
    let v = t.tick();
    assert!(v["flows"]["read"]["errors"].to_string().contains("also read by another compartment"), "{v}");
    assert_eq!(t.posted().len(), before, "nothing posted in the shared place");
}

/// A program backend, as the operator writes one: cpt.channel/1 on stdin and stdout.
const PROGRAM: &str = r#"
import json, os, sys
req = json.load(sys.stdin)
log = os.path.join(os.path.dirname(os.path.abspath(__file__)), "calls.jsonl")
with open(log, "a") as f:
    f.write(json.dumps({"req": req, "token": os.environ.get("CPT_CHANNEL_TOKEN"), "leaked": os.environ.get("CPT_TEST_SECRET")}) + "\n")
print(json.dumps({"id": "m-1"} if req["op"] == "send" else {"messages": []}))
"#;

#[test]
fn an_extension_is_listed_with_its_pin_and_a_program_channel_runs_only_while_its_pin_holds() {
    let t = T::new(OPS);
    let prog = t.config.join("bin/chan.py");
    t.w(&prog, PROGRAM);
    // Pinned below, it is the program itself: one the OS may run.
    cpt::platform::make_executable(&prog).unwrap();
    let sha = cpt::runtime::sha256_file(&prog).unwrap();
    let py = cpt::platform::Facts::host().find("python3").unwrap();
    t.w(
        &t.config.join("channels.toml"),
        &format!("{}[backend.chan]\ncommand = [{:?}, {:?}]\n", t.slack_backend(), py.display().to_string(), prog.display().to_string()),
    );
    t.w(
        &t.root.join("company-c/.label.toml"),
        "compartment = \"company-c\"\nallow = []\n[channel.hook]\nkind = \"program\"\nbackend = \"chan\"\nto = [\"room\"]\n",
    );
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-c\"\nto = [\"hook\"]\nmode = \"live\"\n");

    // The catalog says what each point may do; the listing shows the program unpinned.
    let (ok, out, err) = t.cpt("", &["ext", "points"]);
    assert!(ok && out.contains("never grants") && out.contains("\"translate\""), "{err}");
    let (ok, out, _) = t.cpt("", &["ext", "check"]);
    assert!(ok && out.contains("channel 'chan': its program is not pinned"), "{out}");

    // It runs with a cleared environment: the token, nothing else of the person's.
    let c = cpt::CompartmentId::new("company-c").unwrap();
    let e = cpt::channel::compose(&t.root, &t.state, &c, "hook", "room", None, "deploy done", Default::default(), "person:p", 1).unwrap();
    let out = tree::cpt()
        .args(["autonomy", "tick"])
        .current_dir(&t.root)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SECRET_BACKEND", "file")
        .env("CPT_TEST_SECRET", "do-not-pass")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let calls = fs::read_to_string(t.config.join("bin/calls.jsonl")).unwrap();
    let first: Value = serde_json::from_str(calls.lines().next().unwrap()).unwrap();
    assert_eq!(first["req"], json!({ "schema": "cpt.channel/1", "op": "send", "to": "room", "thread": null, "text": "deploy done", "delivery_id": e.id }));
    assert!(first["leaked"].is_null(), "{first}");

    // Pinned: a changed program is not run.
    t.w(
        &t.config.join("channels.toml"),
        &format!("{}[backend.chan]\ncommand = [{:?}, {:?}]\nsha256 = \"{sha}\"\n", t.slack_backend(), prog.display().to_string(), prog.display().to_string()),
    );
    let (ok, out, _) = t.cpt("", &["ext", "check"]);
    assert!(ok && !out.contains("'chan': its program is not pinned"), "{out}");
    t.w(
        &t.config.join("channels.toml"),
        &format!("{}[backend.chan]\ncommand = [{:?}]\nsha256 = \"{}\"\n", t.slack_backend(), prog.display().to_string(), "0".repeat(64)),
    );
    let (ok, out, _) = t.cpt("", &["ext", "check"]);
    assert!(!ok && out.contains("pinned 0000"), "{out}");
    cpt::channel::compose(&t.root, &t.state, &c, "hook", "room", None, "second", Default::default(), "person:p", 2).unwrap();
    // The operator's file changed: nothing runs on its own until the person accepts it.
    let (ok, _, err) = t.cpt("", &["autonomy", "tick"]);
    assert!(!ok && err.contains("channels.toml (changed)") && err.contains("cpt ext accept"), "{err}");
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|l| l["event"] == "extensions-changed"));
    let (ok, _, err) = t.cpt("", &["ext", "accept"]);
    assert!(!ok && err.contains("for a person at a terminal"), "{err}");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let v = t.tick();
    assert!(v["flows"]["sent"].to_string().contains("not run"), "{v}");
    assert_eq!(fs::read_to_string(t.config.join("bin/calls.jsonl")).unwrap().lines().count(), 1);
}

#[test]
fn a_question_that_waits_long_is_said_again_in_its_thread_and_a_held_compartment_is_told() {
    let t = T::new(OPS);
    t.policy("[remind]\nafter = \"4h\"\nevery = \"1d\"\n");
    let (ok, _, _) = t.cpt("company-b", &["send", "ops", "C-OPS", "--text", "status report"]);
    assert!(!ok);
    t.tick();
    let q = t.posted().into_iter().find(|m| m["channel"] == "D-B").unwrap();
    let ts = q["ts"].as_str().unwrap().to_owned();
    // Not yet due.
    let v = t.tick();
    assert!(v["flows"]["reminded"].as_array().unwrap().is_empty(), "{v}");
    // Five hours later: said again in its thread, once.
    let p = t.state.join("queue/queue.json");
    let mut store: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    store["questions"][0]["created"] = json!(cpt::clock::now_unix() - 5 * 3600);
    fs::write(&p, store.to_string()).unwrap();
    let v = t.tick();
    assert_eq!(v["flows"]["reminded"].as_array().unwrap().len(), 1, "{v}");
    assert!(t.posted().iter().any(|m| m["thread_ts"] == ts.as_str() && m["text"].as_str().unwrap().contains("still waits (5 h). Answer at the terminal")));
    let v = t.tick();
    assert!(v["flows"]["reminded"].as_array().unwrap().is_empty(), "once a day: {v}");

    // A hold tells the person, on the compartment's channel.
    let (ok, _, err) = t.cpt("", &["hold", "compartment:company-b", "--reason", "a key failed twice"]);
    assert!(ok, "{err}");
    let v = t.tick();
    assert_eq!(v["flows"]["informed"].as_array().unwrap().len(), 1, "{v}");
    assert!(t.posted().iter().any(|m| m["channel"] == "D-B" && m["text"].as_str().unwrap().contains("a key failed twice")));
    assert!(t.tick()["flows"]["informed"].as_array().unwrap().is_empty());
}

#[test]
fn a_compartment_keeps_its_things_as_long_as_its_label_says_and_no_longer() {
    let t = T::new(&format!("{OPS}[keep]\ninbox = \"1d\"\nsent = \"1d\"\n"));
    assert!(cpt::label::Label::parse("compartment = \"company-b\"\n[keep]\ninbox = \"2h\"\n").unwrap_err().contains("at least a day"));
    // A file taken from the inbox, and one not taken yet.
    let inbox = t.root.join("company-b/inbox/chat");
    t.w(&inbox.join("old.txt"), "minutes of last month");
    let (ok, _, err) = t.cpt("", &["intake", "poll"]);
    assert!(ok, "{err}");
    t.w(&inbox.join("new.txt"), "not read yet");
    // An envelope sent, long ago.
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-b\"\nto = [\"ops\"]\nmode = \"live\"\n");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let e = cpt::channel::compose(&t.root, &t.state, &b, "ops", "C-OPS", None, "weekly", Default::default(), "person:p", 1).unwrap();
    t.tick();
    let fates = t.state.join("send/company-b.json");
    let mut f: Value = serde_json::from_str(&fs::read_to_string(&fates).unwrap()).unwrap();
    assert_eq!(f[&e.id]["status"], "sent");
    f[&e.id]["at"] = json!(1);
    fs::write(&fates, f.to_string()).unwrap();
    for f in ["old.txt", "new.txt"] {
        assert!(Command::new("touch").args(["-t", "202001010000"]).arg(inbox.join(f)).status().unwrap().success());
    }

    let v = t.tick();
    let expired = v["flows"]["expired"].as_array().unwrap();
    assert_eq!(expired.len(), 2, "{v}");
    assert!(!inbox.join("old.txt").exists() && inbox.join("new.txt").exists(), "only what was taken goes");
    assert!(!t.root.join(format!("company-b/out/send/{}.json", e.id)).exists());
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert_eq!(log.iter().filter(|l| l["event"] == "expired" && l["by"] == "label:company-b [keep]").count(), 2);
}

#[test]
fn a_note_becomes_common_only_when_the_person_promotes_it_and_never_with_another_compartments_information() {
    let t = T::new(OPS);
    t.w(&t.root.join("common/.label.toml"), "compartment = \"common\"\nallow = []\n");
    t.w(&t.root.join("company-b/knowledge/howto.md"), "Close the books on the 5th.");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    // A session proposes; the proposal waits in the person's queue.
    let server = cpt::mcp::Server {
        session: Some(b.clone()),
        run: Some("r-k".into()),
        cwd: t.root.join("company-b"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let (_, r) = tree::mcp_call(&server, "propose_knowledge", json!({ "note": "howto.md", "why": "every compartment closes books" }));
    assert!(r.contains("the person decides"), "{r}");
    let (_, r) = tree::mcp_call(&server, "propose_knowledge", json!({ "note": "../company-a/x.md", "why": "x" }));
    assert!(r.contains("a note in the compartment's knowledge/ folder"), "{r}");
    t.tick();
    let (_, out, _) = t.cpt("", &["queue"]);
    let q: Value = serde_json::from_str(&out).unwrap();
    let item = q["items"].as_array().unwrap().iter().find(|x| x["decision"] == "promote").expect("waits").clone();
    let qid = item["id"].as_str().unwrap();
    // Not on a channel, whatever the policy says.
    t.policy("[[via]]\nchannel = \"company-b/ops\"\ndecisions = [\"promote\"]\n");
    let (ok, _, err) = t.cpt("", &["autonomy", "tick"]);
    assert!(!ok && err.contains("not asked on a channel"), "{err}");
    t.policy("");
    // The person promotes it.
    let v = cpt::queue::answer(&t.root, &t.state, &t.config, qid, "promote", "", "person:test", "terminal", 1).unwrap();
    assert!(v.to_string().contains("common/knowledge/howto.md"), "{v}");
    assert_eq!(fs::read_to_string(t.root.join("common/knowledge/howto.md")).unwrap(), "Close the books on the 5th.");
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|l| l["event"] == "promoted" && l["from_compartment"] == "company-b"));

    // A note that carries compartment A's information never becomes common.
    let note = t.root.join("company-b/knowledge/a-prices.md");
    t.w(&note, "A's prices");
    cpt::audit::append(
        &t.root,
        &json!({ "tool": "Write", "access": "write", "allowed": true, "path": note, "compartment": "company-b",
                 "content_sha256": cpt::audit::sha256_hex(b"A's prices"), "derived_from": [{ "agreement": "nda-1", "owner": "company-a" }] }),
    )
    .unwrap();
    let e = cpt::knowledge::promote(&t.root, &t.state, &t.config, &b, "a-prices.md", None, "person:test").unwrap_err();
    assert!(e.message.contains("never becomes common"), "{e}");
    assert!(!t.root.join("common/knowledge/a-prices.md").exists());
}

#[cfg(unix)]
#[test]
fn exact_envelopes_bind_route_and_keep_ambiguous_delivery_in_flight() {
    use cpt::channel::{self, Status};
    let t = T::new(OPS);
    let compartment = cpt::CompartmentId::new("company-b").unwrap();
    let label = t.root.join("company-b/.label.toml");
    let setup = format!("{B_LABEL}[channel.ops]\nkind = 'program'\nbackend = 'local'\nto = ['C-OPS']\n");
    t.w(&label, &format!("{setup}exact_review = true\n"));
    let sha = cpt::runtime::sha256_file(Path::new("/bin/sh")).unwrap();
    let configure = |cmd: &str| {
        t.w(&t.config.join("channels.toml"), &format!("[backend.local]\ncommand = [\"/bin/sh\", \"-c\", {cmd:?}]\nsha256 = {sha:?}\n"));
    };
    configure("cat >/dev/null; echo '{\"id\":\"posted\"}'");
    let now = cpt::clock::now_unix();
    let make =
        |text| channel::compose_draft(&t.root, &t.state, &compartment, "ops", "C-OPS", None, text, Default::default(), "person:test", now, "w1:delivery");
    let envelope = make("approved content").unwrap();
    assert_eq!(make("approved content").unwrap().id, envelope.id);
    assert!(make("changed content").is_err());
    let preview = channel::inspect(&t.root, &t.state, &t.config, &compartment, &envelope.id).unwrap();
    let deliver = |preview: &Value| {
        channel::deliver_reviewed(
            &t.root,
            &t.state,
            &t.config,
            &envelope,
            preview["review_sha256"].as_str().unwrap(),
            preview["expires_at"].as_i64().unwrap(),
            "person:test",
            cpt::clock::now_unix(),
        )
    };
    t.w(&label, &setup);
    assert!(channel::deliver(&t.root, &t.state, &t.config, &envelope, "policy:test", now).is_err());
    t.w(&label, &format!("{setup}exact_review = true\n"));
    configure("cat >/dev/null; exit 1");
    assert!(deliver(&preview).unwrap_err().message.contains("changed since review"));
    assert_eq!(channel::fates(&t.state, &compartment).unwrap()[&envelope.id].status, Status::Pending);
    let preview = channel::inspect(&t.root, &t.state, &t.config, &compartment, &envelope.id).unwrap();
    // A hold on sending stops even a reviewed delivery, as a refusal.
    assert!(cpt::autonomy::hold(&t.root, &t.state, "decision:send", "checking", "person:test").unwrap());
    let held = deliver(&preview).unwrap_err();
    assert!(held.message.contains("held by scope decision:send") && held.kind == cpt::ErrorKind::Refused, "{held:?}");
    assert!(cpt::autonomy::unhold(&t.root, &t.state, "decision:send", "person:test").unwrap());
    assert_eq!(channel::fates(&t.state, &compartment).unwrap()[&envelope.id].status, Status::Pending);
    assert!(deliver(&preview).is_err());
    assert_eq!(channel::fates(&t.state, &compartment).unwrap()[&envelope.id].status, Status::Sending);
    assert_eq!(make("approved content").unwrap().id, envelope.id);
    assert!(deliver(&preview).unwrap_err().message.contains("not pending"));
}

#[cfg(unix)]
#[test]
fn an_envelope_rewritten_in_its_folder_after_cpt_send_wrote_it_is_not_sent() {
    use cpt::channel;
    let t = T::new(OPS);
    let compartment = cpt::CompartmentId::new("company-b").unwrap();
    let label = t.root.join("company-b/.label.toml");
    t.w(&label, &format!("{B_LABEL}[channel.ops]\nkind = 'program'\nbackend = 'local'\nto = ['C-OPS']\n"));
    let sha = cpt::runtime::sha256_file(Path::new("/bin/sh")).unwrap();
    let posted = t.config.join("posted.txt");
    t.w(
        &t.config.join("channels.toml"),
        &format!(
            "[backend.local]\ncommand = [\"/bin/sh\", \"-c\", {:?}]\nsha256 = {sha:?}\n",
            format!("cat >{}; echo '{{\"id\":\"posted\"}}'", posted.display())
        ),
    );
    let now = cpt::clock::now_unix();
    let e = channel::compose(&t.root, &t.state, &compartment, "ops", "C-OPS", None, "what the person reads", Default::default(), "session:test", now).unwrap();
    // A session rewrites the envelope in out/ before the person's answer reads it again.
    let (path, mut changed) = channel::load_envelope(&t.root, &compartment, &e.id).unwrap();
    changed.text = "something else".into();
    std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
    let (_, read) = channel::load_envelope(&t.root, &compartment, &e.id).unwrap();
    let err = channel::deliver(&t.root, &t.state, &t.config, &read, "person:test", now).unwrap_err();
    assert!(err.message.contains("changed since cpt send wrote it"), "{err}");
    assert_eq!(err.kind, cpt::ErrorKind::Refused);
    assert!(!posted.exists(), "nothing went out");
}

#[cfg(unix)]
#[test]
fn a_work_envelope_is_invalid_after_retraction_even_when_the_same_bytes_are_accepted_again() {
    use cpt::{channel, work};
    let t = T::new(OPS);
    let compartment = cpt::CompartmentId::new("company-b").unwrap();
    let dir = t.root.join("company-b");
    let place = work::Place { root: t.root.clone(), dir: dir.clone(), compartment: compartment.clone() };
    t.w(&dir.join(".label.toml"), &format!("{B_LABEL}[channel.ops]\nkind = 'program'\nbackend = 'local'\nexact_review = true\nto = ['C-OPS']\n"));
    let pin = cpt::runtime::sha256_file(Path::new("/bin/sh")).unwrap();
    let command = "cat >/dev/null; echo '{\"id\":\"posted\"}'";
    t.w(&t.config.join("channels.toml"), &format!("[backend.local]\ncommand = [\"/bin/sh\", \"-c\", {command:?}]\nsha256 = {pin:?}\n"));
    let path = dir.join("work/summary.md");
    t.w(&path, "approved text");
    let id = work::open(&place, "Summarize", vec![work::Criterion::Artifact(path)], "person:test").unwrap();
    let now = cpt::clock::now_unix();
    let draft = || channel::draft_work(&place, &t.state, "ops", "C-OPS", &id, 0, "person:test", now);
    assert!(draft().is_err());
    work::evidence(&place, &id, 0, "", "person:test").unwrap();
    work::deliver(&place, &id, "", "person:test").unwrap();
    let output = work::verdict(&place, &id, work::Verdict::Accept, "", "person:test").unwrap().remove(0);
    let original = draft().unwrap();
    assert_eq!(draft().unwrap().id, original.id);
    let preview = channel::inspect(&t.root, &t.state, &t.config, &compartment, &original.id).unwrap();
    let deliver = |envelope: &channel::Envelope, preview: &Value| {
        channel::deliver_reviewed(
            &t.root,
            &t.state,
            &t.config,
            envelope,
            preview["review_sha256"].as_str().unwrap(),
            preview["expires_at"].as_i64().unwrap(),
            "person:test",
            cpt::clock::now_unix(),
        )
    };
    t.w(&output, "changed output");
    let refused = deliver(&original, &preview).unwrap_err();
    assert!(refused.message.contains("differs from its evidence"), "{refused}");
    t.w(&output, "approved text");
    work::retract(&place, &id, "take back the artifact", "person:test").unwrap();
    assert!(deliver(&original, &preview).is_err());
    work::verdict(&place, &id, work::Verdict::Accept, "", "person:test").unwrap();
    assert!(deliver(&original, &preview).unwrap_err().message.contains("no longer matches"));
    let fresh = draft().unwrap();
    assert_ne!(original.id, fresh.id);
    let preview = channel::inspect(&t.root, &t.state, &t.config, &compartment, &fresh.id).unwrap();
    assert_eq!(deliver(&fresh, &preview).unwrap(), "posted");
    let audit = cpt::audit::read(&t.root, None, None).unwrap();
    let sends: Vec<_> = audit.iter().filter(|e| e["event"] == "sending").collect();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0]["artifact"]["work"], id);
}

#[test]
fn a_session_proposes_a_wider_label_for_its_own_compartment_and_the_person_applies_it_with_one_word() {
    let t = T::new(OPS);
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let server = cpt::mcp::Server {
        session: Some(b.clone()),
        run: Some("r-l".into()),
        cwd: t.root.join("company-b"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let before = std::fs::read_to_string(t.root.join("company-b/.label.toml")).unwrap();
    let wider = format!("{before}\n# widened\n[role.reader]\nllms = []\n");
    let (_, r) = tree::mcp_call(&server, "propose_label_change", json!({ "text": wider, "why": "a reader role" }));
    assert!(r.contains("waits in the person's queue"), "{r}");
    assert_eq!(std::fs::read_to_string(t.root.join("company-b/.label.toml")).unwrap(), before, "not applied by proposing");
    let (_, out, _) = t.cpt("", &["queue"]);
    let q: Value = serde_json::from_str(&out).unwrap();
    let item = q["items"].as_array().unwrap().iter().find(|x| x["decision"] == "label").expect("waits").clone();
    let qid = item["id"].as_str().unwrap();
    // A rule's answer does not apply it; the person's one word does.
    assert!(cpt::queue::answer(&t.root, &t.state, &t.config, qid, "apply", "", "policy:r-1 (owner P)", "terminal", 1).is_err());
    cpt::queue::answer(&t.root, &t.state, &t.config, qid, "apply", "", "person:test", "terminal", 1).unwrap();
    assert!(std::fs::read_to_string(t.root.join("company-b/.label.toml")).unwrap().contains("# widened"));
}

#[test]
fn a_session_proposes_autonomy_rules_and_the_person_applies_them_with_one_word() {
    let t = T::new(OPS);
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let server = cpt::mcp::Server {
        session: Some(b.clone()),
        run: Some("r-policy".into()),
        cwd: t.root.join("company-b"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let rules = "[[rule]]\ndecision = \"external\"\ncompartment = \"company-b\"\nwhat = [\"revoke\"]\nto = [\"agy\"]\nmode = \"shadow\"\n";
    let (ok, r) = tree::mcp_call(&server, "propose_autonomy", json!({ "rules": rules, "why": "revoke a stale client" }));
    assert!(ok, "{r}");
    assert!(r.contains("waits in the person's queue"), "{r}");
    assert_eq!(fs::read_to_string(t.config.join("autonomy.toml")).unwrap(), "owner = \"P\"\n", "not applied by proposing");

    let (_, out, _) = t.cpt("", &["queue"]);
    let q: Value = serde_json::from_str(&out).unwrap();
    let item = q["items"].as_array().unwrap().iter().find(|x| x["decision"] == "policy").expect("waits").clone();
    assert!(item["title"].as_str().unwrap_or_default().contains("revoke a stale client"), "{item}");
    let qid = item["id"].as_str().unwrap();
    assert!(cpt::queue::answer(&t.root, &t.state, &t.config, qid, "apply", "", "policy:r-1 (owner P)", "terminal", 1).is_err());
    cpt::queue::answer(&t.root, &t.state, &t.config, qid, "apply", "", "person:test", "terminal", 1).unwrap();
    let written = fs::read_to_string(t.config.join("autonomy.toml")).unwrap();
    assert!(written.contains("decision = \"external\"") && written.contains("to = [\"agy\"]"), "{written}");

    for rules in [
        "[[rule]]\ndecision = \"accept\"\ncompartment = \"company-a\"\n",
        "[[rule]]\ndecision = \"accept\"\ncompartment = \"*\"\n",
        "[[rule]]\ndecision = \"accept\"\n",
    ] {
        let (ok, r) = tree::mcp_call(&server, "propose_autonomy", json!({ "rules": rules, "why": "too wide" }));
        assert!(!ok && r.contains("alone"), "{rules}: {r}");
    }
    let (ok, r) = tree::mcp_call(
        &server,
        "propose_autonomy",
        json!({ "rules": "[[rule]]\ndecision = \"policy\"\ncompartment = \"company-b\"\n", "why": "take over the policy" }),
    );
    assert!(!ok && r.contains("never delegated"), "{r}");
}

#[cfg(unix)]
#[test]
fn a_session_proposes_an_mcp_setup_for_its_own_compartment_and_nothing_is_written() {
    let t = T::new(OPS);
    let home = t.root.parent().unwrap().join("home-mcp-proposal");
    fs::create_dir_all(home.join(".gemini/config")).unwrap();
    let mut cmd = tree::cpt();
    cmd.args(["mcp"])
        .current_dir(t.root.join("company-b"))
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SESSION", "company-b")
        .env("CPT_RUN", "r-mcp-proposal")
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    writeln!(
        child.stdin.as_mut().unwrap(),
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "propose_mcp_setup",
                "arguments": {
                    "destination": "agy",
                    "client": "agy",
                    "server_name": "cpt-internal-proposed",
                    "why": "try the scoped bridge"
                }
            }
        })
    )
    .unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let reply: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert!(text.contains("waits in the person's queue"), "{text}");

    assert!(!home.join(".gemini/config/mcp_config.json").exists());
    let waiting = cpt::proposal::waiting(&t.state).unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].what, cpt::proposal::What::Mcp);
    assert_eq!(waiting[0].compartment, "company-b");
    assert_eq!(waiting[0].by, "agent:r-mcp-proposal");
    assert!(!waiting[0].text.contains("CPT_EXTERNAL_GRANT"), "no token or client env is in the proposal");
}

#[test]
fn a_kind_that_names_a_bundled_program_runs_it_beside_cpt_with_the_backends_settings_and_the_compartments_token() {
    let t = T::new(OPS);
    // No command: the program bundled with cpt (cpt-channel-slack beside cpt); the operator
    // only points it at the fake API.
    t.w(&t.config.join("channels.toml"), &format!("[backend.slack]\nenv = {{ CPT_SLACK_API = {:?} }}\n", t.base));
    let (ok, out, err) = t.cpt("", &["ext", "list"]);
    assert!(ok, "{err}");
    let bundled = slack_exe().display().to_string();
    assert!(out.contains(&bundled), "the listing shows the bundled program it runs: {out}");
    // A live rule decides: it goes out at once, through the bundled program.
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-b\"\nto = [\"ops\"]\nmode = \"live\"\n");
    let (ok, out, err) = t.cpt("company-b", &["send", "ops", "C-OPS", "--text", "from the bundled program"]);
    assert!(ok, "{out}{err}");
    assert!(t.posted().iter().any(|m| m["channel"] == "C-OPS" && m["text"] == "from the bundled program"));
    assert!(t.slack.lock().unwrap().auth.iter().all(|a| a.ends_with("Bearer xoxb-test-token")));
}

#[test]
fn a_bundled_program_that_is_not_there_says_how_to_get_it_and_the_token_is_never_a_setting() {
    let e = cpt::channel::bundled("nosuch").unwrap_err();
    assert!(e.contains("cpt-channel-nosuch") && e.contains("[backend.nosuch] command"), "{e}");
    let t = T::new(OPS);
    t.w(&t.config.join("channels.toml"), "[backend.slack]\nenv = { CPT_CHANNEL_TOKEN = \"xoxb-in-a-file\" }\n");
    let e = cpt::channel::Programs::load(&t.config).unwrap_err();
    assert!(e.contains("CPT_CHANNEL_TOKEN is cpt's own"), "{e}");
    t.w(&t.config.join("channels.toml"), "[backend.slack]\nenv = { \"lower case\" = \"x\" }\n");
    assert!(cpt::channel::Programs::load(&t.config).unwrap_err().contains("names are A-Z"));
}

#[test]
fn a_backend_may_not_set_variables_that_load_other_code_than_its_pinned_program() {
    let t = T::new(OPS);
    for k in ["LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "PATH", "PYTHONPATH", "CPT_EXE", "XDG_CONFIG_HOME"] {
        t.w(&t.config.join("channels.toml"), &format!("[backend.local]\nenv = {{ {k} = \"/tmp/x\" }}\n"));
        let e = cpt::channel::Programs::load(&t.config).unwrap_err();
        assert!(e.contains(&format!("env {k:?}")) && e.contains("may not set"), "{k}: {e}");
    }
    t.w(&t.config.join("channels.toml"), "[backend.local]\nenv = { API_BASE = \"https://example.test\" }\n");
    assert!(cpt::channel::Programs::load(&t.config).is_ok());
    // A backend's program keeps its own CPT_<ID>_* settings, and no other CPT_ name.
    t.w(&t.config.join("channels.toml"), "[backend.slack]\nenv = { CPT_SLACK_API = \"https://slack.example/api\" }\n");
    assert!(cpt::channel::Programs::load(&t.config).is_ok());
    t.w(&t.config.join("channels.toml"), "[backend.local]\nenv = { CPT_SLACK_API = \"https://slack.example/api\" }\n");
    assert!(cpt::channel::Programs::load(&t.config).is_err());
}

#[cfg(unix)]
#[test]
fn the_person_reviewing_an_exact_delivery_sees_the_backends_settings() {
    use cpt::channel;
    let t = T::new(OPS);
    let compartment = cpt::CompartmentId::new("company-b").unwrap();
    t.w(&t.root.join("company-b/.label.toml"), &format!("{B_LABEL}[channel.ops]\nkind = 'program'\nbackend = 'local'\nto = ['C-OPS']\nexact_review = true\n"));
    let sha = cpt::runtime::sha256_file(Path::new("/bin/sh")).unwrap();
    t.w(
        &t.config.join("channels.toml"),
        &format!(
        "[backend.local]\ncommand = [\"/bin/sh\", \"-c\", \"cat >/dev/null; echo '{{}}'\"]\nsha256 = {sha:?}\nenv = {{ API_BASE = \"https://example.test\" }}\n"
    ),
    );
    let e = channel::compose_draft(
        &t.root,
        &t.state,
        &compartment,
        "ops",
        "C-OPS",
        None,
        "reviewed text",
        Default::default(),
        "person:test",
        cpt::clock::now_unix(),
        "w1:review",
    )
    .unwrap();
    let preview = channel::inspect(&t.root, &t.state, &t.config, &compartment, &e.id).unwrap();
    assert_eq!(preview["transport"]["env"], json!({ "API_BASE": "https://example.test" }), "{preview}");
}

/// The bundled program is handed the compartment's token, so it is taken only from beside
/// the running cpt: one of that name found on PATH is not run.
#[test]
fn a_bundled_program_on_path_but_not_beside_cpt_is_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let name = format!("cpt-channel-onpathonly{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(dir.path().join(&name), "#!/bin/sh\n").unwrap();
    let path =
        std::env::join_paths(std::iter::once(dir.path().to_path_buf()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).unwrap();
    // Prepending a folder holding only this file changes nothing for the other tests.
    unsafe { std::env::set_var("PATH", path) };
    let e = cpt::channel::bundled("onpathonly").unwrap_err();
    assert!(e.contains("beside cpt"), "{e}");
}

/// One request to the Slack program, as cpt makes it: cleared environment, request on stdin.
fn slack_program(base: &str, token: Option<&str>, req: Value) -> (bool, Value, String) {
    let mut c = Command::new(slack_exe());
    c.env_clear().env("CPT_SLACK_API", base).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(t) = token {
        c.env("CPT_CHANNEL_TOKEN", t);
    }
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(req.to_string().as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    (o.status.success(), serde_json::from_slice(&o.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn the_slack_program_speaks_the_channel_protocol_reads_in_order_and_never_without_its_token() {
    let (base, slack) = fake_slack();
    let (ok, v, err) = slack_program(&base, Some("xoxb-1"), json!({ "schema": "cpt.channel/1", "op": "send", "to": "C1", "thread": null, "text": "hi" }));
    assert!(ok && v["id"].as_str().is_some_and(|id| id.ends_with(".000100")), "{v}{err}");
    assert_eq!(slack.lock().unwrap().posted[0]["unfurl_links"], false);
    slack.lock().unwrap().history.insert(
        "C1".into(),
        vec![
            json!({ "ts": "30.2", "user": "U1", "text": "second" }),
            json!({ "ts": "30.1", "user": "U1", "text": "first" }),
            json!({ "ts": "20.0", "user": "U1", "text": "before since" }),
            json!({ "ts": "30.3", "bot_id": "B1", "text": "a bot" }),
            json!({ "ts": "30.4", "user": "U2", "text": "a reply", "thread_ts": "30.1" }),
        ],
    );
    let (ok, v, err) = slack_program(&base, Some("xoxb-1"), json!({ "schema": "cpt.channel/1", "op": "read", "from": "C1", "thread": null, "since": "25.0" }));
    assert!(ok, "{err}");
    let ids: Vec<&str> = v["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["30.1", "30.2", "30.3", "30.4"], "oldest first, after since");
    assert_eq!(v["messages"][2]["bot"], true);
    assert_eq!(v["messages"][3]["thread"], "30.1");
    // No token: it says how to give one, and calls nothing.
    let calls = slack.lock().unwrap().auth.len();
    let (ok, _, err) = slack_program(&base, None, json!({ "schema": "cpt.channel/1", "op": "send", "to": "C1", "text": "x" }));
    assert!(!ok && err.contains("needs its token") && err.contains("cpt secret set"), "{err}");
    assert_eq!(slack.lock().unwrap().auth.len(), calls);
    // What Slack does not do is said, without the token.
    let (ok, _, err) = slack_program(&base, Some("xoxb-SECRET"), json!({ "schema": "cpt.channel/1", "op": "pin", "to": "C1" }));
    assert!(!ok && err.contains("unknown op"), "{err}");
    let (ok, _, err) = slack_program("http://127.0.0.1:9", Some("xoxb-SECRET"), json!({ "schema": "cpt.channel/1", "op": "send", "to": "C1", "text": "x" }));
    assert!(!ok && err.starts_with("slack chat.postMessage") && !err.contains("xoxb-SECRET"), "{err}");
}

#[test]
fn the_slack_program_says_where_reading_starts_in_its_own_ids_so_cpt_never_writes_one() {
    let (base, slack) = fake_slack();
    // An empty place: the cursor is now, in Slack's ts.
    let (ok, v, err) = slack_program(&base, Some("xoxb-1"), json!({ "schema": "cpt.channel/1", "op": "read", "from": "C9", "thread": null, "since": null }));
    assert!(ok, "{err}");
    let cursor = v["cursor"].as_str().unwrap();
    let secs: u64 = cursor.strip_suffix(".000000").unwrap().parse().unwrap();
    assert!(secs > 1_700_000_000, "{v}");
    // A place with messages: its last one.
    slack
        .lock()
        .unwrap()
        .history
        .insert("C1".into(), vec![json!({ "ts": "30.2", "user": "U1", "text": "b" }), json!({ "ts": "30.1", "user": "U1", "text": "a" })]);
    let (_, v, _) = slack_program(&base, Some("xoxb-1"), json!({ "schema": "cpt.channel/1", "op": "read", "from": "C1", "thread": null, "since": null }));
    assert_eq!(v["cursor"], "30.2");
    // Nothing after since: where it was.
    let (_, v, _) = slack_program(&base, Some("xoxb-1"), json!({ "schema": "cpt.channel/1", "op": "read", "from": "C1", "thread": null, "since": "31.0" }));
    assert_eq!((v["messages"].as_array().unwrap().len(), v["cursor"].as_str()), (0, Some("31.0")));
}

/// A program that reads from a file beside it and answers no cursor.
const READER: &str = r#"
import json, os, sys
req = json.load(sys.stdin)
here = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(here, "reads.jsonl"), "a") as f:
    f.write(json.dumps(req) + "\n")
p = os.path.join(here, "msgs.json")
msgs = json.load(open(p)) if os.path.exists(p) else []
since = req.get("since")
print(json.dumps({"messages": [m for m in msgs if since is None or m["id"] > since]}))
"#;

#[test]
fn a_place_whose_first_read_names_neither_a_message_nor_a_cursor_stays_a_first_read_so_history_shown_later_is_not_news() {
    let t = T::new(OPS);
    let prog = t.config.join("bin/reader.py");
    t.w(&prog, READER);
    let py = cpt::platform::Facts::host().find("python3").unwrap();
    t.w(
        &t.config.join("channels.toml"),
        &format!("{}[backend.reader]\ncommand = [{:?}, {:?}]\n", t.slack_backend(), py.display().to_string(), prog.display().to_string()),
    );
    t.w(
        &t.root.join("company-c/.label.toml"),
        "compartment = \"company-c\"\nallow = []\n[intake.chat]\nkind = \"drop\"\n[channel.room]\nkind = \"program\"\nbackend = \"reader\"\nperson = \"U1\"\nlisten = [\"R\"]\ninbox = \"chat\"\n",
    );
    t.tick(); // the first read: the program answers nothing, and no cursor
              // Then it answers with the place's whole history: still where reading starts, not news.
    t.w(&t.config.join("bin/msgs.json"), r#"[{"id": "a1", "user": "U1", "text": "old"}, {"id": "a2", "user": "U1", "text": "older still"}]"#);
    let v = t.tick();
    assert!(v["flows"]["read"]["landed"].as_array().is_none_or(|l| l.is_empty()), "{v}");
    let reads: Vec<Value> = fs::read_to_string(t.config.join("bin/reads.jsonl")).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(reads.iter().filter(|r| r["from"] == "R").take(2).all(|r| r["since"].is_null()), "cpt makes up no id: {reads:?}");
    // What is written after that is news, read after the last message it saw.
    t.w(
        &t.config.join("bin/msgs.json"),
        r#"[{"id": "a1", "user": "U1", "text": "old"}, {"id": "a2", "user": "U1", "text": "older still"}, {"id": "a3", "user": "U1", "text": "new"}]"#,
    );
    let v = t.tick();
    assert_eq!(v["flows"]["read"]["landed"].as_array().unwrap().len(), 1, "{v}");
    let reads: Vec<Value> = fs::read_to_string(t.config.join("bin/reads.jsonl")).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(reads.iter().rfind(|r| r["from"] == "R").unwrap()["since"], "a2");
}

#[test]
fn channel_choices_need_the_named_extension_and_the_person_in_the_same_tree() {
    let t = T::new(OPS);
    let other = T::new(OPS);
    t.w(&t.config.join("ext/notes.toml"), "[cpt]\nscopes=['company-b']\n");
    let reg = cpt::store::registered(&t.config, "notes").unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let ask = |root: &Path, prompt: &str, personal: bool| {
        let req = serde_json::from_value(json!({
            "schema":"cpt.dialog/1","op":"ask","ext":"notes","scope":"company-b","kind":"choose",
            "options":["draft","publish"],"prompt":prompt,"person_only":personal
        }))
        .unwrap();
        cpt::dialog::put(root, &t.state, &reg, &req, cpt::clock::now_unix()).unwrap().id
    };
    let policy = "[[via]]\nchannel='company-b/ops'\ndecisions=['answer']\n";
    t.policy(&format!("{policy}dialog_choices=['*']\n"));
    assert!(cpt::autonomy::load(&t.config).is_err());
    t.policy("[[via]]\nchannel='company-b/ops'\ndecisions=['send']\ndialog_choices=['notes']\n");
    assert!(cpt::autonomy::load(&t.config).is_err());
    t.policy(policy);
    let first = ask(&t.root, "First choice", false);
    let foreign = ask(&other.root, "Other tree", false);
    t.tick();
    let get = |id: &str| cpt::queue::get(&t.state, id).unwrap();
    assert!(get(&foreign).posted.is_empty());
    let message = |prompt: &str| t.posted().into_iter().find(|m| m["text"].as_str().unwrap().contains(prompt)).unwrap();
    let reply = |m: Value, user: &str, text: &str| {
        let ts = m["ts"].as_str().unwrap();
        t.slack.lock().unwrap().replies.insert(ts.to_owned(), vec![json!({"ts":"3000000040.000100","user":user,"text":text,"thread_ts":ts})]);
    };
    let first_msg = message("First choice");
    assert!(first_msg["text"].as_str().unwrap().contains("Answer at the terminal"));
    reply(first_msg, "U1", "publish");
    t.tick();
    assert!(get(&first).answer.is_none());
    t.policy(&format!("{policy}dialog_choices=['notes']\n"));
    let confirm = serde_json::from_value(json!({
        "schema":"cpt.dialog/1","op":"ask","ext":"notes","scope":"company-b",
        "kind":"confirm","prompt":"Confirm draft?"
    }))
    .unwrap();
    let confirm_id = cpt::dialog::put(&t.root, &t.state, &reg, &confirm, cpt::clock::now_unix()).unwrap().id;
    let second = ask(&t.root, "Second choice", false);
    let personal = ask(&t.root, "Personal choice", true);
    let stranger = ask(&t.root, "Third choice", false);
    t.tick();
    let second_msg = message("Second choice");
    assert!(second_msg["text"].as_str().unwrap().contains("draft | publish"));
    assert!(message("Personal choice")["text"].as_str().unwrap().contains("Answer at the terminal"));
    reply(message("Confirm draft?"), "U1", "YES");
    reply(second_msg, "U1", "DRAFT Keep this version");
    reply(message("Personal choice"), "U1", "publish");
    reply(message("Third choice"), "U2", "publish");
    t.tick();
    assert_eq!(cpt::dialog::view(&get(&confirm_id))["value"], "yes");
    let answer = get(&second).answer.unwrap();
    assert_eq!(answer.by, "person:U1@company-b/ops");
    assert_eq!(answer.word, "draft");
    assert_eq!(answer.note.own(), Some("Keep this version"));
    assert!(get(&personal).answer.is_none());
    assert!(get(&stranger).answer.is_none());
    let allowed = |q: &cpt::queue::Question| cpt::queue::answers_here(&t.root, &t.state, &t.config, &cpt::autonomy::load(&t.config).unwrap(), q, "ops");
    assert!(allowed(&get(&stranger)));
    t.policy(&format!("{policy}dialog_choices=['other']\n"));
    assert!(!allowed(&get(&stranger)));
    t.policy(&format!("{policy}dialog_choices=['notes']\n"));
    t.w(&reg.file, "[cpt]\nscopes=['company-b']\n# not accepted yet\n");
    assert!(!allowed(&get(&stranger)));
}

#[test]
fn a_backends_sha256_is_checked_when_channels_toml_is_read() {
    let d = std::env::temp_dir().join(format!("cpt-channels-pin-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let write = |sha: &str| fs::write(d.join("channels.toml"), format!("[backend.chan]\ncommand = [\"/bin/sh\"]\nsha256 = {sha:?}\n")).unwrap();
    // Not 64 hex digits: the whole file is refused when read, not only when the backend runs.
    for bad in ["abc".to_owned(), "g".repeat(64), "0".repeat(63), format!("{} ", "0".repeat(64))] {
        write(&bad);
        let e = cpt::channel::Programs::load(&d).unwrap_err();
        assert!(e.contains("[backend.chan] sha256") && e.contains("64 hex digits") && e.contains("shasum -a 256"), "{e}");
        assert!(cpt::channel::Programs::get(&d, "chan", true).is_err());
    }
    // Uppercase is the same digest, kept lowercase.
    write(&"AB".repeat(32));
    assert_eq!(cpt::channel::Programs::load(&d).unwrap().backend["chan"].sha256.as_deref(), Some("ab".repeat(32).as_str()));
    // Larger than a config file is read: refused, not read in part.
    fs::write(d.join("channels.toml"), format!("# {}\n", "x".repeat(cpt::ext::MAX_CONFIG_TEXT))).unwrap();
    assert!(cpt::channel::Programs::load(&d).unwrap_err().contains("longer than the limit of 1048576 bytes"));
    let _ = fs::remove_dir_all(&d);
}

/// A receiver that takes each id once; while `down` is there its answer is lost after it took it.
const RECEIVER: &str = r#"
import json, os, sys
req = json.load(sys.stdin)
here = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(here, "posts.txt"), "a") as f:
    f.write(str(req.get("delivery_id")) + "\n")
if os.path.exists(os.path.join(here, "down")):
    sys.exit(1)
print(json.dumps({"id": "m-" + req["delivery_id"]}))
"#;

/// A tree whose company-b sends on `ops` to [`RECEIVER`], by a live rule. `extra`: more of the channel.
fn receiver(extra: &str) -> (T, cpt::CompartmentId) {
    let t = T::new(OPS);
    let prog = t.config.join("bin/receiver.py");
    t.w(&prog, RECEIVER);
    t.w(&t.config.join("bin/down"), "");
    let py = cpt::platform::Facts::host().find("python3").unwrap();
    t.w(&t.config.join("channels.toml"), &format!("[backend.recv]\ncommand = [{:?}, {:?}]\n", py.display().to_string(), prog.display().to_string()));
    receiver_label(&t, extra);
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-b\"\nto = [\"ops\"]\nmode = \"live\"\n");
    (t, cpt::CompartmentId::new("company-b").unwrap())
}

fn receiver_label(t: &T, extra: &str) {
    t.w(&t.root.join("company-b/.label.toml"), &format!("{B_LABEL}[channel.ops]\nkind = \"program\"\nbackend = \"recv\"\nto = [\"room\"]\n{extra}"));
}

fn posts(t: &T) -> Vec<String> {
    fs::read_to_string(t.config.join("bin/posts.txt")).unwrap_or_default().lines().map(str::to_owned).collect()
}

fn say_to_room(t: &T, c: &cpt::CompartmentId, text: &str) -> String {
    let now = cpt::clock::now_unix();
    cpt::channel::compose(&t.root, &t.state, c, "ops", "room", None, text, Default::default(), "person:p", now).unwrap().id
}

/// Change what cpt keeps of when `id` is posted again (time passes).
fn set_resend(t: &T, id: &str, field: &str, value: i64) {
    let p = t.state.join("send/company-b.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    assert!(v[id]["resend"].is_object(), "{v}");
    v[id]["resend"][field] = json!(value);
    fs::write(&p, v.to_string()).unwrap();
}

#[test]
fn a_post_of_unknown_outcome_goes_again_with_its_id_where_the_receiver_takes_an_id_once() {
    use cpt::channel::{fates, Status};
    let (t, c) = receiver("resend_by_id = true\n");
    let id = say_to_room(&t, &c, "the loop stopped");
    let before = cpt::clock::now_unix();
    t.tick();
    let f = fates(&t.state, &c).unwrap().remove(&id).unwrap();
    let r = f.resend.expect("kept to be posted again");
    assert!(f.status == Status::Sending && r.tries == 1, "{r:?}");
    // Later than cpt waits for a program: the first post is over by then.
    assert!(r.next > before + cpt::runtime::ANSWER_DEADLINE.as_secs() as i64, "{r:?}");
    t.tick();
    assert_eq!(posts(&t).len(), 1, "not before it is due");
    // Due, but sending is held; then the destination is no longer allowed.
    set_resend(&t, &id, "next", 0);
    assert!(cpt::autonomy::hold(&t.root, &t.state, "decision:send", "checking", "person:test").unwrap());
    t.tick();
    assert_eq!(posts(&t).len(), 1, "held");
    assert!(cpt::autonomy::unhold(&t.root, &t.state, "decision:send", "person:test").unwrap());
    let label = fs::read_to_string(t.root.join("company-b/.label.toml")).unwrap();
    t.w(&t.root.join("company-b/.label.toml"), &label.replace("\"room\"", "\"other\""));
    assert!(t.tick()["flows"]["sent"].to_string().contains("no longer sends to"));
    assert_eq!(posts(&t).len(), 1, "refused");
    t.w(&t.root.join("company-b/.label.toml"), &label);
    // The receiver is back: the same id, once more, and it is sent.
    fs::remove_file(t.config.join("bin/down")).unwrap();
    let v = t.tick();
    assert_eq!(v["flows"]["sent"][0]["attempt"], 2, "{v}");
    assert_eq!(posts(&t), [id.clone(), id.clone()]);
    let f = fates(&t.state, &c).unwrap().remove(&id).unwrap();
    assert!(f.status == Status::Sent && f.resend.is_none() && f.by.unwrap().starts_with("policy:"));
    t.tick();
    assert_eq!(posts(&t).len(), 2, "a sent one stays sent");
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let tries: Vec<_> = log.iter().filter(|l| l["event"] == "sending").map(|l| l["attempt"].clone()).collect();
    assert_eq!(tries, [json!(1), json!(2)]);
}

#[test]
fn an_envelope_posted_as_often_as_it_may_be_is_told_once_and_its_note_ends_when_the_outcome_is_recorded() {
    let (t, c) = receiver("resend_by_id = true\n");
    let tries = say_to_room(&t, &c, "one");
    let old = say_to_room(&t, &c, "two");
    t.tick();
    let count = posts(&t).len();
    for id in [&tries, &old] {
        set_resend(&t, id, "next", 0);
    }
    set_resend(&t, &tries, "tries", 7);
    set_resend(&t, &old, "first", cpt::clock::now_unix() - 24 * 60 * 60);
    let notes = || {
        let (_, out, _) = t.cpt("", &["queue"]);
        let v: Value = serde_json::from_str(&out).unwrap();
        v["items"].as_array().unwrap().iter().filter(|q| q["title"].as_str().unwrap().contains("not posted again")).count()
    };
    t.tick();
    assert_eq!((posts(&t).len(), notes()), (count, 2));
    t.tick();
    assert_eq!((posts(&t).len(), notes()), (count, 2), "told once");
    cpt::channel::reconcile(&t.root, &t.state, &c, &tries, "m-1", "person:test", cpt::clock::now_unix()).unwrap();
    t.tick();
    assert_eq!(notes(), 1, "its outcome is recorded");
}

#[test]
fn a_post_made_without_the_declaration_never_goes_again_and_taking_it_back_stops_the_rest() {
    let (t, c) = receiver("");
    let plain = say_to_room(&t, &c, "undeclared");
    t.tick();
    receiver_label(&t, "resend_by_id = true\n");
    let declared = say_to_room(&t, &c, "declared");
    t.tick();
    assert_eq!(posts(&t), [plain.clone(), declared.clone()], "the first went out before its receiver was said to drop ids");
    assert!(cpt::channel::fates(&t.state, &c).unwrap()[&plain].resend.is_none());
    receiver_label(&t, "");
    set_resend(&t, &declared, "next", 0);
    t.tick();
    receiver_label(&t, "resend_by_id = true\n");
    t.tick();
    assert_eq!(posts(&t).len(), 2);
}

const HOOK_SECRET: &str = "0123456789abcdef0123456789abcdef";

/// A post as it came: its headers (names in lowercase) and its body.
type Post = (BTreeMap<String, String>, String);

/// A webhook receiver: one connection a post, answered with the next of `answers` (a status
/// and a body) and kept.
fn hook_receiver(answers: Vec<(&'static str, &'static str)>) -> (String, Arc<Mutex<Vec<Post>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/cpt", l.local_addr().unwrap());
    let got = Arc::new(Mutex::new(Vec::new()));
    let kept = got.clone();
    std::thread::spawn(move || {
        for ((status, answer), conn) in answers.into_iter().zip(l.incoming().flatten()) {
            let mut r = BufReader::new(conn.try_clone().unwrap());
            let mut w = conn;
            let mut headers = BTreeMap::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = line.trim().split_once(": ") {
                    headers.insert(k.to_ascii_lowercase(), v.to_owned());
                }
            }
            let mut body = vec![0; headers["content-length"].parse().unwrap()];
            r.read_exact(&mut body).unwrap();
            kept.lock().unwrap().push((headers, String::from_utf8(body).unwrap()));
            write!(w, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
        }
    });
    (url, got)
}

/// One request to the webhook program, as cpt makes it: cleared environment, request on stdin.
fn webhook_program(secret: &str, req: Value) -> (bool, Value, String) {
    let mut c = Command::new(tree::package_exe("cpt-channel-webhook"));
    c.env_clear().env("CPT_CHANNEL_TOKEN", secret).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(req.to_string().as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    (o.status.success(), serde_json::from_slice(&o.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&o.stderr).into_owned())
}

/// The receiver's check as the program's README shows it, run by Python: another
/// implementation than the one that signed.
fn readme_check(headers: &BTreeMap<String, String>, body: &str) -> bool {
    let readme = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/channel-webhook/README.md")).unwrap();
    let code = readme.split("```python").nth(1).unwrap().split("```").next().unwrap();
    let given = json!({ "X-Cpt-Timestamp": headers["x-cpt-timestamp"], "X-Cpt-Signature": headers["x-cpt-signature"] }).to_string();
    let run = format!("{code}\nimport json, sys\nprint(signed(sys.argv[1], json.loads(sys.argv[2]), sys.argv[3].encode()))");
    let python = cpt::platform::Facts::host().find("python3").unwrap();
    let o = Command::new(python).args(["-c", &run, HOOK_SECRET, &given, body]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim() == "True"
}

#[test]
fn an_envelope_goes_to_a_webhook_signed_and_again_with_its_id_when_the_receiver_was_down() {
    let (url, got) = hook_receiver(vec![("503 Service Unavailable", ""), ("200 OK", "{\"id\":\"r-1\"}")]);
    let t = T::new(OPS);
    let c = cpt::CompartmentId::new("company-b").unwrap();
    t.w(
        &t.root.join("company-b/.label.toml"),
        &format!("{B_LABEL}[channel.agent]\nkind = \"webhook\"\ntoken = \"agent-hook\"\nto = [{url:?}]\nresend_by_id = true\n"),
    );
    // No `command`: the program bundled with cpt, found beside it.
    tree::package_exe("cpt-channel-webhook");
    t.w(&t.config.join("channels.toml"), "");
    cpt::secrets::Store::new(&t.config, cpt::secrets::Backend::File).set(&c, "agent-hook", HOOK_SECRET).unwrap();
    t.policy("[[rule]]\ndecision = \"send\"\ncompartment = \"company-b\"\nto = [\"agent\"]\nmode = \"live\"\n");
    let now = cpt::clock::now_unix();
    let e = cpt::channel::compose(&t.root, &t.state, &c, "agent", &url, None, "ループが止まりました", Default::default(), "person:p", now).unwrap();
    let first = t.tick();
    assert!(first["flows"]["sent"].to_string().contains("HTTP 503"), "{first}");
    set_resend(&t, &e.id, "next", 0);
    t.tick();
    let fate = cpt::channel::fates(&t.state, &c).unwrap().remove(&e.id).unwrap();
    assert_eq!((fate.status, fate.posted.as_deref()), (cpt::channel::Status::Sent, Some("r-1")));

    let got = got.lock().unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].1, got[1].1, "the same body under the same id");
    let schema = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/channel-webhook/schemas/cpt.webhook-1.schema.json")).unwrap();
    let schema = jsonschema::validator_for(&serde_json::from_str(&schema).unwrap()).unwrap();
    for (headers, body) in got.iter() {
        let v: Value = serde_json::from_str(body).unwrap();
        assert!(schema.is_valid(&v), "{v}");
        assert_eq!(v, json!({ "schema": "cpt.webhook/1", "delivery_id": e.id, "to": url, "thread": null, "text": "ループが止まりました" }));
        assert_eq!(headers["x-cpt-delivery-id"], e.id);
        assert!(!format!("{headers:?}{body}").contains(HOOK_SECRET), "the secret is not posted");
        assert!(readme_check(headers, body));
        assert!(!readme_check(headers, &body.replace("null", "\"x\"")), "a changed body is not signed");
    }
}

#[test]
fn the_webhook_program_refuses_what_it_should_not_carry_and_takes_a_2xx_as_received() {
    let send = |to: &str| json!({ "schema": "cpt.channel/1", "op": "send", "to": to, "thread": null, "text": "hi", "delivery_id": "e1" });
    let (url, got) = hook_receiver(vec![("204 No Content", ""), ("200 OK", "{\"id\":\"two words\"}"), ("302 Found", ""), ("400 Bad Request", "")]);
    // Received, whatever its answer says: the id is the envelope's own.
    for _ in 0..2 {
        assert_eq!(webhook_program(HOOK_SECRET, send(&url)).1, json!({ "id": "e1" }));
    }
    for status in ["HTTP 302", "HTTP 400"] {
        let (ok, _, err) = webhook_program(HOOK_SECRET, send(&url));
        assert!(!ok && err.contains(status) && !err.contains(HOOK_SECRET), "{err}");
    }
    // None of these reaches a receiver.
    let refused = |secret: &str, req: Value, why: &str| {
        let (ok, _, err) = webhook_program(secret, req);
        assert!(!ok && err.contains(why), "{why}: {err}");
    };
    refused("short", send(&url), "at least 32");
    for to in ["http://agent.example/cpt", "https://u:p@agent.example/cpt", "https://agent.example/cpt?key=1"] {
        refused(HOOK_SECRET, send(to), "use HTTPS");
    }
    let mut own_words = send(&url);
    own_words.as_object_mut().unwrap().remove("delivery_id");
    refused(HOOK_SECRET, own_words, "envelopes only");
    refused(HOOK_SECRET, json!({ "schema": "cpt.channel/1", "op": "read", "from": url }), "only sends");
    assert_eq!(got.lock().unwrap().len(), 4);
}

/// A post failure is kept beside its envelope as a fixed class word, never its text, so
/// delivery health can be told outside without quoting a path or a program's words.
#[test]
fn post_failures_classify_into_fixed_words() {
    let class = cpt::channel::error_class;
    assert_eq!(class("no channel program cpt-channel-webhook beside cpt: install it there"), "channel_program_missing");
    assert_eq!(class("cannot start /private/path/prog: No such file"), "channel_program_unusable");
    assert_eq!(class("the channel backend prog did not answer within 30 s and was stopped"), "channel_timeout");
    assert_eq!(class("http send: HTTP 500"), "http_status");
    assert_eq!(class("http send: connection refused"), "http_unreachable");
    assert_eq!(class("cpt-channel-webhook failed: the signing secret must be at least 32 characters"), "channel_program_failed");
    assert_eq!(class("something else entirely"), "transport_failed");
}
