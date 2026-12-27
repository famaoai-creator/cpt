//! `cpt-notify` against the real `cpt` in a tree of its own.
#![cfg(unix)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tree {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    cpt: PathBuf,
}

impl Tree {
    /// None when `cpt` is not built beside this program and `CPT_TEST_BIN` is not set.
    fn new(settings: &str) -> Option<Tree> {
        let cpt = match std::env::var_os("CPT_TEST_BIN") {
            Some(p) => PathBuf::from(p).canonicalize().expect("CPT_TEST_BIN must point to cpt"),
            None => Some(Path::new(env!("CARGO_BIN_EXE_cpt-notify")).with_file_name("cpt")).filter(|p| p.is_file()).or_else(|| {
                eprintln!("skipping: cpt is not beside cpt-notify; build cpt or set CPT_TEST_BIN");
                None
            })?,
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = Tree { _tmp: tmp, base, cpt };
        t.write(&format!("tree/{}", cpt_client::layout::ROOT_FILE), "");
        // Both end in three days, which the agenda shows.
        let until = &cpt_client::rfc3339_unix(cpt_client::now_unix() + 3 * 86_400)[..10];
        for c in ["company-a", "company-b"] {
            t.write(&format!("tree/{c}/{}", cpt_client::layout::LABEL_FILE), &format!("compartment = \"{c}\"\nallow = []\nuntil = \"{until}\"\n"));
        }
        t.write("config/ext/notify.toml", settings);
        std::fs::create_dir_all(t.base.join("state")).unwrap();
        Some(t)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn run(&self, program: &Path, args: &[&str]) -> (Option<i32>, String, String) {
        let mut cmd = Command::new(program);
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("CPT_")) {
            cmd.env_remove(k);
        }
        cmd.env(cpt_client::env::CONFIG_DIR, self.base.join("config")).env(cpt_client::env::STATE_DIR, self.base.join("state"));
        let out = cmd.current_dir(self.base.join("tree")).args(args).output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    }

    fn notify(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.extend(["--cpt", self.cpt.to_str().unwrap()]);
        let (code, out, err) = self.run(Path::new(env!("CARGO_BIN_EXE_cpt-notify")), &all);
        assert_eq!(code, Some(0), "{args:?}: {out}{err}");
        serde_json::from_str(&out).unwrap()
    }
}

/// The settings the README shows.
fn readme_settings() -> String {
    let readme = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md")).unwrap();
    readme.split("```toml\n").nth(1).and_then(|s| s.split("```").next()).unwrap().to_owned()
}

#[test]
fn the_readme_settings_judge_the_registered_compartments_and_name_the_others() {
    let Some(t) = Tree::new(&readme_settings()) else { return };
    // Both scopes the README lists: company-a and operator. company-b is not registered.
    let checked = t.notify(&["check-settings"]);
    assert_eq!(checked["compartments"], serde_json::json!(["company-a"]), "{checked}");
    assert_eq!(checked["unregistered"], serde_json::json!(["company-b"]), "{checked}");

    let first = t.notify(&["tick"]);
    assert_eq!((&first["recorded"], &first["frequency_scope"], &first["dropped"]), (&true.into(), &"operator".into(), &0.into()), "{first}");
    assert!(first["audit_cursor"].is_u64(), "{first}");
    let judged = first["decisions"].as_array().unwrap();
    assert!(judged.len() == 1 && judged[0]["compartment"] == "company-a" && judged[0]["reason_code"] == "deadline_within_7d", "{first}");
    let second = t.notify(&["tick"]);
    assert!(second["audit_cursor"].as_u64() > first["audit_cursor"].as_u64(), "{second}");
    assert_eq!(t.notify(&["decisions"])["decisions"].as_array().unwrap().len(), 2);
}

#[test]
fn a_live_outlet_hands_the_notification_to_the_compartments_channel_once() {
    // A dummy program channel (cpt.channel/1) that logs what it is asked to
    // send, and a live send rule, so the envelope is delivered without any
    // real service.
    let settings = "\
quiet_hours = [\"00:00\", \"00:00\"]
[outlet]
mode = \"live\"
[[outlet.route]]
compartment = \"company-a\"
channel = \"hook\"
to = \"room\"
carry = \"summary\"
[[outlet.route]]
compartment = \"company-a\"
channel = \"hook\"
to = \"agent\"
[cpt]
scopes = [\"company-a\", \"operator\"]
";
    let Some(t) = Tree::new(settings) else { return };
    let Some(python) = std::env::var_os("PATH").and_then(|p| cpt_client::platform::find_on("python3", &p)) else {
        eprintln!("skipping: python3 is not on PATH");
        return;
    };
    // company-a ends today: a deadline inside the notify window.
    let today = &cpt_client::rfc3339_unix(cpt_client::now_unix())[..10];
    t.write(
        &format!("tree/company-a/{}", cpt_client::layout::LABEL_FILE),
        &format!("compartment = \"company-a\"\nallow = []\nuntil = \"{today}\"\n[channel.hook]\nkind = \"program\"\nbackend = \"chan\"\nto = [\"room\", \"agent\"]\n"),
    );
    t.write(
        "config/bin/chan.py",
        "import json, os, sys\nreq = json.load(sys.stdin)\nlog = os.path.join(os.path.dirname(os.path.abspath(__file__)), \"calls.jsonl\")\nwith open(log, \"a\") as f:\n    f.write(json.dumps(req) + \"\\n\")\nprint(json.dumps({\"id\": \"m-1\"} if req[\"op\"] == \"send\" else {\"messages\": []}))\n",
    );
    t.write(
        "config/channels.toml",
        &format!("[backend.chan]\ncommand = [{:?}, {:?}]\n", python.display().to_string(), t.base.join("config/bin/chan.py").display().to_string()),
    );
    t.write("config/autonomy.toml", "owner = \"test\"\n[[rule]]\ndecision = \"send\"\ncompartment = \"company-a\"\nto = [\"hook\"]\nmode = \"live\"\n");

    let checked = t.notify(&["check-settings"]);
    assert_eq!(checked["outlet_mode"], "live", "{checked}");
    let routes: Vec<_> = checked["outlet_routes"].as_array().unwrap().iter().map(|r| (r["to"].as_str(), r["carry"].as_str())).collect();
    assert_eq!(routes, [(Some("room"), Some("summary")), (Some("agent"), Some("bell"))], "{checked}");

    let first = t.notify(&["tick"]);
    assert_eq!(first["shadow"], false, "{first}");
    let deliveries = first["outlet"]["deliveries"].as_array().unwrap();
    assert_eq!(deliveries.len(), 2, "{first}");
    assert!(deliveries.iter().all(|d| d["state"] == "delivered"), "{first}");
    assert_eq!(deliveries[0]["channel"], "hook", "{first}");
    let calls = std::fs::read_to_string(t.base.join("config/bin/calls.jsonl")).unwrap();
    let sent: Vec<Value> = calls.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|r: &Value| r["op"] == "send").collect();
    assert_eq!(sent.len(), 2, "{calls}");
    assert_eq!(sent[0]["to"], "room");
    assert!(sent[0]["text"].as_str().unwrap().contains("cpt-notify:"), "{sent:?}");
    assert!(sent[0]["text"].as_str().unwrap().contains("Why now:"), "{sent:?}");
    assert_eq!(sent[1]["to"], "agent");
    assert!(sent[1]["text"].as_str().unwrap().contains("deadline") && !sent[1]["text"].as_str().unwrap().contains("Why now:"), "{sent:?}");

    // The same fact is not handed again, and the ledger says what happened.
    let second = t.notify(&["tick"]);
    assert!(second["outlet"]["deliveries"].as_array().unwrap().is_empty(), "{second}");
    let rows = t.notify(&["deliveries"])["deliveries"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["notice"], rows[1]["notice"], "one notification: {rows:?}");
    assert_eq!((rows[0]["state"].as_str(), rows[0]["attempts"].as_i64()), (Some("delivered"), Some(1)));
    assert!(rows[0]["envelope"].as_str().is_some_and(|e| !e.is_empty()), "{rows:?}");
}

#[test]
fn an_envelope_that_waits_for_the_person_is_not_notified_about() {
    // No send rule, and queue decisions notify at once: the envelope's own
    // question in cpt queue would be the next candidate.
    let settings = "\
quiet_hours = [\"00:00\", \"00:00\"]
queue_notify_after_hours = 0
[deadline]
notify_within_hours = 100
[outlet]
mode = \"live\"
[[outlet.route]]
compartment = \"company-a\"
channel = \"hook\"
to = \"room\"
[cpt]
scopes = [\"company-a\", \"operator\"]
";
    let Some(t) = Tree::new(settings) else { return };
    let until = &cpt_client::rfc3339_unix(cpt_client::now_unix() + 3 * 86_400)[..10];
    t.write(
        &format!("tree/company-a/{}", cpt_client::layout::LABEL_FILE),
        &format!("compartment = \"company-a\"\nallow = []\nuntil = \"{until}\"\n[channel.hook]\nkind = \"program\"\nbackend = \"chan\"\nto = [\"room\"]\n"),
    );
    let first = t.notify(&["tick"]);
    assert_eq!(first["outlet"]["deliveries"][0]["state"], "waiting", "{first}");
    let envelope = first["outlet"]["deliveries"][0]["envelope"].as_str().unwrap().to_owned();
    let (_, queue, _) = t.run(&t.cpt, &["queue", "list"]);
    assert!(queue.contains(&format!("send:company-a:{envelope}")), "{queue}");
    let second = t.notify(&["tick"]);
    assert!(second["candidates"].as_array().unwrap().iter().all(|c| c["kind"] != "queue_decision"), "{second}");
    // Withdrawn: cpt send status says so.
    assert_eq!(t.run(&t.cpt, &["send", "withdraw", &envelope]).0, Some(0));
    let third = t.notify(&["tick"]);
    assert_eq!(third["outlet"]["deliveries"][0]["state"], "closed", "{third}");
}

#[test]
fn feedback_observation_and_the_report_use_the_real_store() {
    let Some(t) = Tree::new(&readme_settings()) else { return };
    let tick = t.notify(&["tick"]);
    let fact = tick["decisions"][0]["fact_key"].as_str().unwrap();
    // The ledger keeps the reaction with the decision it is about.
    let said = t.notify(&["feedback", fact, "--verdict", "too-late", "--note", "a week earlier"]);
    assert_eq!((&said["reaction"], &said["source"]), (&"too_late".into(), &"person".into()), "{said}");
    assert_eq!(t.notify(&["observe"])["recorded"], 0, "still open, and the person spoke");
    let report = t.notify(&["report"]);
    assert_eq!((&report["feedback"]["rated_facts"], &report["truncated"]), (&1.into(), &false.into()), "{report}");
    assert_eq!(report["proposals"], serde_json::json!([]), "one correction is no pattern");
}
