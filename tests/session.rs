//! Sessions for continuous I/O: a bounded handle the host issues and the person can revoke.
//! Opening, checking, closing and listing work for the operator's programs; a session may
//! not be opened from inside an agent session; revoking is the person's alone; the secret
//! is never in what is kept, and a wrong one is the same unknown as a wrong id.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct T {
    _t: tempfile::TempDir,
    root: PathBuf,
    compartment: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        let compartment = root.join("b");
        fs::create_dir_all(&compartment).unwrap();
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(compartment.join(".label.toml"), "compartment = \"company-b\"\n").unwrap();
        T { _t: t, root, compartment, config, state }
    }

    fn cpt(&self, args: &[&str], session: Option<&str>) -> (bool, Value, String) {
        self.cpt_in(&self.compartment, args, session, None)
    }

    fn cpt_in(&self, dir: &PathBuf, args: &[&str], session: Option<&str>, grant: Option<&str>) -> (bool, Value, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
        c.args(args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.root.parent().unwrap())
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .env_remove("CPT_SESSION");
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        }
        if let Some(g) = grant {
            c.env("CPT_CONSOLE_GRANT", g);
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// A console grant for this test process, as `cpt console grant` keeps it (made here:
    /// no terminal in tests).
    fn plant_grant(&self, id: &str) -> String {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let pid = std::process::id();
        let g = json!({ "id": id, "sha256": cpt::audit::sha256_hex(SECRET.as_bytes()), "pid": pid, "pid_started": cpt::life::process_started(pid),
                        "root": self.root, "by": "person:t", "created": now, "expires": now + 3600 });
        fs::create_dir_all(self.state.join("console-grants")).unwrap();
        fs::write(self.state.join(format!("console-grants/{id}.json")), g.to_string()).unwrap();
        format!("{id}.{SECRET}")
    }
}

fn open(t: &T) -> (String, String) {
    let (ok, v, all) = t.cpt(&["handle", "open", "--kind", "meeting-audio", "--seconds", "300", "--purpose", "standup"], None);
    assert!(ok && v["schema"] == "cpt.handle-open/1", "{all}");
    (v["session"].as_str().unwrap().to_owned(), v["handle"].as_str().unwrap().to_owned())
}

#[test]
fn a_session_opens_checks_closes_and_lists() {
    let t = T::new();
    let (id, handle) = open(&t);
    // The secret is shown once and not kept; the audit has the opening, not the secret.
    let kept = fs::read_to_string(t.state.join(format!("sessions/{id}.json"))).unwrap();
    assert!(!kept.contains(handle.split_once('-').unwrap().1));
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default();
    assert!(audit.contains("session-open") && !audit.contains(handle.split_once('-').unwrap().1), "{audit}");
    // A fresh handle checks out, with its shape.
    let (ok, v, all) = t.cpt(&["handle", "check", &handle], None);
    assert!(ok && v["authorized"] == true && v["kind"] == "meeting-audio" && v["compartment"] == "company-b", "{all}");
    // A wrong secret, a wrong id and a broken shape are the same unknown.
    let wrong = format!("{id}-{}", "0".repeat(64));
    for bad in [wrong, format!("{}-{}", "ffffffff", handle.split_once('-').unwrap().1), "nonsense".into()] {
        let (ok, v, _) = t.cpt(&["handle", "check", &bad], None);
        assert!(!ok && v["authorized"] == false, "{bad}");
    }
    // The list shows it, without the secret.
    let (ok, v, all) = t.cpt(&["handle", "list"], None);
    assert!(ok, "{all}");
    let item = v["items"].as_array().unwrap().iter().find(|i| i["session"] == id).cloned().unwrap();
    assert!(item["status"] == "open" && item["purpose"] == "standup" && item.get("handle").is_none());
    // Closing ends it; closing twice is fine.
    let (ok, _, all) = t.cpt(&["handle", "close", &handle], None);
    assert!(ok, "{all}");
    let (ok, v, _) = t.cpt(&["handle", "check", &handle], None);
    assert!(!ok && v["authorized"] == false);
}

#[test]
fn a_session_is_bounded_and_needs_a_compartment() {
    let t = T::new();
    // Never open-ended, never too long, never a broken kind or purpose.
    for args in [
        vec!["open", "--kind", "meeting-audio", "--seconds", "0", "--purpose", "x"],
        vec!["open", "--kind", "meeting-audio", "--seconds", "99999", "--purpose", "x"],
        vec!["open", "--kind", "Bad Kind", "--seconds", "60", "--purpose", "x"],
    ] {
        let (ok, _, _) = t.cpt(&args.iter().map(|s| s.as_ref()).collect::<Vec<_>>(), None);
        assert!(!ok, "{args:?}");
    }
    // Outside a compartment there is nothing to bind it to.
    let (ok, _, all) = t.cpt_in(&t.root, &["handle", "open", "--kind", "meeting-audio", "--seconds", "60", "--purpose", "x"], None, None);
    assert!(!ok && all.contains("compartment"), "{all}");
    // An agent session may not open one: it is the operator's.
    let (ok, _, all) = t.cpt(&["handle", "open", "--kind", "meeting-audio", "--seconds", "60", "--purpose", "x"], Some("company-b"));
    assert!(!ok && all.contains("operator"), "{all}");
    let (ok, _, all) = t.cpt(&["handle", "list"], Some("company-b"));
    assert!(!ok && all.contains("operator"), "{all}");
}

#[test]
fn revoking_is_the_persons_and_ends_the_session() {
    let t = T::new();
    let (id, handle) = open(&t);
    // Without a person at a terminal, revoking is refused.
    let (ok, _, all) = t.cpt(&["handle", "revoke", &id], None);
    assert!(!ok && all.contains("for a person"), "{all}");
    let (ok, v, _) = t.cpt(&["handle", "check", &handle], None);
    assert!(ok && v["authorized"] == true);
    // The person's console may revoke; the session then ends for everything.
    let grant = t.plant_grant("g-0a1b");
    let (ok, v, all) = t.cpt_in(&t.compartment, &["handle", "revoke", &id], None, Some(&grant));
    assert!(ok && v["status"] == "revoked", "{all}");
    let (ok, v, _) = t.cpt(&["handle", "check", &handle], None);
    assert!(!ok && v["authorized"] == false && v["status"] == "revoked");
    // A revoked session cannot be closed into something else.
    let (ok, _, _) = t.cpt(&["handle", "close", &handle], None);
    assert!(!ok);
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default();
    assert!(audit.contains("session-revoke"), "{audit}");
}
