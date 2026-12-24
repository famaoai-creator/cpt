//! Memory made visible, and forgotten in meaning units: `cpt memory` lists the agents'
//! memory notes, the transcripts and the knowledge notes, and `cpt memory forget` removes
//! notes — never transcripts — recorded in the audit log before they go. While a session
//! of the compartment runs, forgetting is refused; a transcript or a skill is never a
//! target; what still mentions the text in a transcript is reported as remaining.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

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
        fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n").unwrap();
        let t = T { _t: t, base, root, config, state };
        // Claude's memory of the compartment: a memory note, a transcript, and knowledge.
        let home = t.agents().join("company-b");
        fs::create_dir_all(home.join("projects/-work/memory")).unwrap();
        fs::write(home.join("projects/-work/memory/people.md"), "Mori leads the Osaka office.\nTanaka handles billing.\n").unwrap();
        fs::write(home.join("projects/-work/memory/prefs.md"), "The person prefers short answers.\n").unwrap();
        fs::create_dir_all(home.join("projects/-work")).unwrap();
        fs::write(home.join("projects/-work/aaa00000-1111.jsonl"), "{\"type\":\"user\",\"text\":\"asked about Tanaka\"}\n").unwrap();
        fs::create_dir_all(t.root.join("b/knowledge")).unwrap();
        fs::write(t.root.join("b/knowledge/vendors.md"), "Tanaka of Acme sends the invoices.\n").unwrap();
        t
    }

    fn agents(&self) -> PathBuf {
        self.state.join("agents")
    }

    fn env(&self, c: &mut Command) {
        c.env_clear()
            .env("HOME", &self.base)
            .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()))
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_SECRET_BACKEND", "file");
    }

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

    /// A running session of company-b: a launch recorded with a live sleeper's pid.
    fn running_session(&self, run: &str) -> std::process::Child {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        cpt::life::start_with(&self.root, &cpt::CompartmentId::new("company-b").unwrap(), run, "claude", child.id(), Default::default()).unwrap();
        child
    }

    fn units(&self, c: &Value) -> Vec<Value> {
        c["compartments"][0]["units"].as_array().cloned().unwrap_or_default()
    }
}

#[test]
fn the_memory_is_listed_by_kind_with_the_units_names() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["memory", "company-b"], None);
    assert!(ok, "{all}");
    let units = t.units(&v);
    let note = units.iter().find(|u| u["unit"] == "claude/projects/-work/memory/people.md").unwrap_or_else(|| panic!("no note: {units:?}"));
    assert_eq!(note["kind"], "note");
    let tr = units.iter().find(|u| u["unit"].as_str().unwrap_or_default().ends_with(".jsonl")).expect("a transcript");
    assert_eq!(tr["kind"], "transcript");
    let k = units.iter().find(|u| u["unit"] == "knowledge/vendors.md").expect("knowledge");
    assert_eq!(k["kind"], "knowledge");
    assert!(v["compartments"][0]["notes"].as_u64().unwrap() >= 2);
    assert_eq!(v["compartments"][0]["transcripts"], 1);
}

#[test]
fn about_shows_only_what_mentions_it_with_counts() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["memory", "company-b", "--about", "tanaka"], None);
    assert!(ok, "{all}");
    let units = t.units(&v);
    assert_eq!(units.len(), 3, "the note, the knowledge note and the transcript: {units:?}");
    assert!(units.iter().all(|u| u["matches"].as_u64().unwrap_or_default() >= 1), "{units:?}");
    // Case-insensitive, and nothing else is listed.
    assert!(units.iter().any(|u| u["unit"].as_str().unwrap_or_default().contains("people.md")));
    assert!(!units.iter().any(|u| u["unit"].as_str().unwrap_or_default().contains("prefs.md")));
}

#[test]
fn forgetting_notes_removes_them_recorded_first_and_reports_the_transcripts_remaining() {
    let t = T::new();
    let grant = t.grant();
    let (ok, v, all) = t.cpt(&["memory", "forget", "company-b", "--about", "tanaka"], Some(&grant));
    assert!(ok, "{all}");
    let forgotten: Vec<&str> = v["forgotten"].as_array().unwrap().iter().filter_map(|u| u["unit"].as_str()).collect();
    assert_eq!(forgotten.len(), 2, "the memory note and the knowledge note: {v}");
    assert!(forgotten.iter().any(|u| u.contains("people.md")));
    assert!(forgotten.iter().any(|u| u.contains("vendors.md")));
    // The files are gone; the untouched note stays.
    let home = t.agents().join("company-b");
    assert!(!home.join("projects/-work/memory/people.md").exists());
    assert!(home.join("projects/-work/memory/prefs.md").exists());
    assert!(!t.root.join("b/knowledge/vendors.md").exists());
    // The transcript remains, reported.
    assert!(home.join("projects/-work/aaa00000-1111.jsonl").exists());
    let remaining: Vec<&str> = v["remaining"].as_array().unwrap().iter().filter_map(|u| u.as_str()).collect();
    assert_eq!(remaining.len(), 1, "{v}");
    assert!(remaining[0].ends_with(".jsonl"));
    // Recorded before they went, with their hashes.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let events: Vec<_> = log.iter().filter(|e| e["tool"] == "cpt memory").map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(events, ["memory-forget-requested", "memory-forgotten", "memory-forget-requested", "memory-forgotten"]);
    let rows: Vec<&Value> = log.iter().filter(|l| l["event"] == "memory-forgotten").collect();
    assert_eq!(rows.len(), 2, "{log:?}");
    assert!(rows.iter().all(|r| r["content_sha256"].as_str().is_some_and(|s| s.len() == 64)), "{rows:?}");
    assert!(rows.iter().all(|r| r["by"].as_str().is_some()), "{rows:?}");
}

#[test]
fn forgetting_named_units_and_never_a_transcript_or_a_skill() {
    let t = T::new();
    let grant = t.grant();
    // By name: one note forgotten.
    let (ok, v, all) = t.cpt(&["memory", "forget", "company-b", "--file", "claude/projects/-work/memory/prefs.md"], Some(&grant));
    assert!(ok, "{all}");
    assert_eq!(v["forgotten"].as_array().unwrap().len(), 1);
    // A transcript is refused, and nothing goes.
    let (ok, _, all) = t.cpt(&["memory", "forget", "company-b", "--file", "claude/projects/-work/aaa00000-1111.jsonl"], Some(&grant));
    assert!(!ok, "{all}");
    assert!(all.contains("transcript"), "{all}");
    assert!(t.agents().join("company-b/projects/-work/aaa00000-1111.jsonl").exists());
    // A unit that is not there is refused.
    let (ok, _, all) = t.cpt(&["memory", "forget", "company-b", "--file", "claude/projects/-work/memory/no-such.md"], Some(&grant));
    assert!(!ok, "{all}");
    assert!(all.contains("no such memory unit"), "{all}");
    // Nothing named at all is a usage error.
    let (ok, _, all) = t.cpt(&["memory", "forget", "company-b"], Some(&grant));
    assert!(!ok, "{all}");
}

#[test]
fn forgetting_is_refused_while_a_session_of_the_compartment_runs() {
    let t = T::new();
    let mut sleeper = t.running_session("r1");
    let grant = t.grant();
    let (ok, _, all) = t.cpt(&["memory", "forget", "company-b", "--file", "claude/projects/-work/memory/people.md"], Some(&grant));
    assert!(!ok, "{all}");
    assert!(all.contains("running"), "{all}");
    assert!(t.agents().join("company-b/projects/-work/memory/people.md").exists());
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
}

#[test]
fn a_session_never_forgets_and_a_memory_rule_may() {
    let t = T::new();
    // No grant, no terminal: not the person, and no rule — refused.
    let (ok, _, all) = t.cpt(&["memory", "forget", "company-b", "--file", "claude/projects/-work/memory/people.md"], None);
    assert!(!ok, "{all}");
    assert!(t.agents().join("company-b/projects/-work/memory/people.md").exists());
    // A live memory rule of the person's policy decides for a program.
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"memory\"\ncompartment = \"company-b\"\nmode = \"live\"\n").unwrap();
    let (ok, v, all) = t.cpt(&["memory", "forget", "company-b", "--file", "claude/projects/-work/memory/people.md"], None);
    assert!(ok, "{all}");
    assert_eq!(v["forgotten"].as_array().unwrap().len(), 1, "{v}");
    assert!(!t.agents().join("company-b/projects/-work/memory/people.md").exists());
}

#[test]
fn topic_reports_protected_matches_and_incomplete_searches() {
    let t = T::new();
    let skill = t.root.join("b/knowledge/skills/demo");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "Tanaka").unwrap();
    fs::write(t.root.join("b/knowledge/binary.md"), [0xff]).unwrap();
    fs::write(t.agents().join("company-b/projects/-work/big.jsonl"), vec![b'x'; (1 << 20) + 1]).unwrap();
    let (ok, v, all) = t.cpt(&["memory", "company-b", "--about", "tanaka"], None);
    assert!(ok, "{all}");
    let skipped = &v["compartments"][0]["unscanned"];
    assert_eq!(skipped.as_array().unwrap().len(), 2, "{all}");
    let (ok, v, all) = t.cpt(&["memory", "forget", "company-b", "--about", "tanaka"], Some(&t.grant()));
    assert!(ok, "{all}");
    assert_eq!(&v["unscanned"], skipped);
    assert_eq!(v["remaining"].as_array().unwrap().len(), 2, "{all}");
    assert!(v["remaining"].to_string().contains("SKILL.md"));
    assert!(skill.join("SKILL.md").exists());
}

#[test]
fn unsuccessful_removal_is_never_audited_as_forgotten() {
    use std::os::unix::fs::PermissionsExt;
    let t = T::new();
    let d = t.root.join("b/knowledge");
    let old = fs::metadata(&d).unwrap().permissions();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::File::create(d.join("probe")).is_ok() {
        fs::set_permissions(&d, old).unwrap();
        return;
    }
    let (ok, v, all) = t.cpt(&["memory", "forget", "company-b", "--file", "knowledge/vendors.md"], Some(&t.grant()));
    fs::set_permissions(&d, old).unwrap();
    assert!(!ok, "{all}");
    assert_eq!(v["kept"].as_array().unwrap().len(), 1, "{all}");
    assert!(d.join("vendors.md").exists());
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let events: Vec<_> = log.iter().filter(|e| e["tool"] == "cpt memory").map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(events, ["memory-forget-requested", "memory-forget-failed"]);
}

#[test]
fn a_note_without_an_auditable_hash_stays_in_place() {
    use std::os::unix::fs::PermissionsExt;
    let t = T::new();
    let path = t.root.join("b/knowledge/vendors.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&path).is_ok() {
        return;
    }
    let (ok, v, all) = t.cpt(&["memory", "forget", "company-b", "--file", "knowledge/vendors.md"], Some(&t.grant()));
    assert!(!ok && path.exists(), "{all}");
    assert_eq!(v["kept"][0]["why"], "could not hash file");
    let (ok, v, all) = t.cpt(&["audit", "show", "-n", "1", "--compartment", "company-b"], None);
    assert!(ok, "{all}");
    assert_eq!(v["event"]["event"], "memory-forget-failed", "{all}");
    assert_eq!(v["event"]["reason"], "hash");
}

#[test]
fn forgetting_refuses_a_linked_knowledge_directory() {
    let t = T::new();
    let path = t.root.join("b/knowledge");
    let other = t.base.join("other");
    fs::rename(&path, &other).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    let (ok, _, all) = t.cpt(&["memory", "forget", "company-b", "--about", "tanaka"], Some(&t.grant()));
    assert!(!ok && other.join("vendors.md").exists(), "{all}");
    assert!(t.agents().join("company-b/projects/-work/memory/people.md").exists());
}
