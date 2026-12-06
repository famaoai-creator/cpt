//! The person's operations, delegated: a program outside every session does them only when
//! a live rule of the person's policy says so, with keys (read-only agents that must say
//! OK) where the rule names them; a session never does.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The stand-in key: reads the file the task names and says CONCERNS if it holds LEAK.
const AGENT: &str = r#"
import json, os, re, sys
sid = "fake-%d" % os.getpid()
print(json.dumps({"type": "system", "subtype": "init", "session_id": sid}), flush=True)
for line in sys.stdin:
    msg = json.loads(line)["message"]["content"]
    m = re.search(r"Read the file (.+?)\. Its contents", msg)
    body = open(m.group(1)).read() if m else ""
    answer = "CONCERNS: it leaks" if "LEAK" in body else "OK, nothing to hold back"
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer, "session_id": sid}), flush=True)
"#;

const READER: &str = "llms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\n";

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    agent: PathBuf,
}

impl T {
    fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("work");
        let t = T { root: root.clone(), state: base.join("state"), config: base.join("config"), agent: base.join("bin/fake-claude"), _tmp: tmp };
        t.w(&root.join(cpt::ROOT_FILE), "");
        t.w(
            &root.join("company-b/.label.toml"),
            &format!("compartment = \"company-b\"\nallow = [\"claude\"]\n[role.checker]\n{READER}[role.second]\n{READER}[role.writer]\nllms = [\"claude\"]\nshell = false\nwrite = [\"work\"]\n"),
        );
        t.w(&root.join("company-c/.label.toml"), "compartment = \"company-c\"\nallow = []\n");
        t.w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
        t.w(&t.agent, &format!("#!/bin/sh\nexec python3 -c '{}' \"$@\"\n", AGENT.replace('\'', "'\\''")));
        Command::new("chmod").arg("+x").arg(&t.agent).status().unwrap();
        fs::create_dir_all(&t.state).unwrap();
        fs::create_dir_all(&t.config).unwrap();
        t
    }
    fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn policy(&self, rules: &str) {
        self.w(&self.config.join("autonomy.toml"), &format!("owner = \"P\"\n{rules}"));
    }
    fn cpt_in(&self, dir: &str, args: &[&str], session: Option<&str>) -> (bool, String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cpt"));
        cmd.args(args)
            .current_dir(self.root.join(dir))
            .env_remove("CPT_SESSION")
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_CLAUDE", &self.agent)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(s) = session {
            cmd.env("CPT_SESSION", s);
        }
        let out = cmd.output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn cpt(&self, args: &[&str]) -> (bool, String, String) {
        self.cpt_in("", args, None)
    }
    fn log(&self) -> Vec<serde_json::Value> {
        cpt::audit::read(&self.root, None, None).unwrap()
    }
}

#[test]
fn a_program_needs_a_live_rule_and_the_shadow_only_records() {
    let t = T::new();
    let (ok, _, err) = t.cpt(&["new", "company-d"]);
    assert!(!ok && err.contains("is for a person at a terminal") && err.contains("no rule delegates it"), "{err}");
    t.policy("[[rule]]\ndecision = \"new\"\n");
    let (ok, _, err) = t.cpt(&["new", "company-d"]);
    assert!(!ok && err.contains("shadow"), "{err}");
    let ledger: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(t.state.join("autonomy/decided.json")).unwrap()).unwrap();
    assert_eq!((ledger.len(), ledger[0]["mode"].as_str()), (1, Some("shadow")));
    assert!(!t.root.join("company-d").exists());
    t.policy("[[rule]]\ndecision = \"new\"\nmode = \"live\"\n");
    let (ok, _, err) = t.cpt(&["new", "company-d"]);
    assert!(ok, "{err}");
    assert!(t.root.join("company-d/.label.toml").is_file());
    assert!(t.log().iter().any(|l| l["event"] == "new" && l["by"].as_str().unwrap().starts_with("policy:r-")));
}

#[test]
fn a_session_never_does_it_whatever_the_rules() {
    let t = T::new();
    t.policy("[[rule]]\ndecision = \"new\"\nmode = \"live\"\n");
    let (ok, _, err) = t.cpt_in("company-b", &["new", "company-d"], Some("company-b"));
    assert!(!ok && err.contains("a session never does it"), "{err}");
}

#[test]
fn a_share_goes_only_where_the_rule_says_after_both_keys_say_ok() {
    let t = T::new();
    t.policy("[[rule]]\ndecision = \"share\"\ncompartment = \"company-b\"\nto = [\"company-c\"]\nkeys = [\"checker\", \"second\"]\nmode = \"live\"\n");
    t.w(&t.root.join("company-b/out/clean.md"), "the agreed summary\n");
    t.w(&t.root.join("company-b/out/leak.md"), "LEAK: the other company's price\n");
    let (ok, _, err) = t.cpt_in("company-b", &["share", "out/clean.md", "company-c"], None);
    assert!(ok, "{err}");
    assert!(t.root.join("company-b/share/company-c/clean.md").is_file());
    let keys: Vec<_> = t.log().into_iter().filter(|l| l["event"] == "key").collect();
    assert_eq!(keys.len(), 2);
    assert!(keys.iter().all(|k| k["word"] == "ok"));
    // A key with concerns stops it: the person decides.
    let (ok, _, err) = t.cpt_in("company-b", &["share", "out/leak.md", "company-c"], None);
    assert!(!ok && err.contains("did not say OK"), "{err}");
    assert!(!t.root.join("company-b/share/company-c/leak.md").exists());
    // Not to a company the rule does not name.
    let (ok, _, err) = t.cpt_in("company-b", &["share", "out/clean.md", "company-a"], None);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
}

#[test]
fn a_key_must_be_a_role_that_only_reads() {
    let t = T::new();
    t.policy("[[rule]]\ndecision = \"share\"\nkeys = [\"writer\"]\nmode = \"live\"\n");
    t.w(&t.root.join("company-b/out/clean.md"), "x\n");
    let (ok, _, err) = t.cpt_in("company-b", &["share", "out/clean.md", "company-c"], None);
    assert!(!ok && err.contains("must only read"), "{err}");
}

#[test]
fn a_microphone_is_never_a_rules_and_close_keeps_data_unless_the_rule_says() {
    let t = T::new();
    t.w(&t.root.join("self/.label.toml"), "compartment = \"self\"\npersonal = true\nallow = []\n[intake.mic]\nkind = \"device\"\ndevice = \"microphone\"\nseconds = 5\n");
    t.policy("[[rule]]\ndecision = \"capture\"\nmode = \"live\"\n[[rule]]\ndecision = \"close\"\nmode = \"live\"\n");
    let (ok, _, err) = t.cpt(&["device", "capture", "mic"]);
    assert!(!ok && err.contains("microphone or a camera"), "{err}");
    let (ok, _, err) = t.cpt(&["close", "company-c", "--delete-data"]);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
}

#[test]
fn a_tick_without_rules_does_nothing() {
    let t = T::new();
    let (ok, out, err) = t.cpt(&["autonomy", "tick"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["done"], serde_json::json!([]));
}

#[test]
fn a_rule_written_in_cedar_lets_a_program_add_only_the_company_it_names() {
    let t = T::new();
    t.policy("");
    t.w(
        &t.config.join("autonomy.cedar"),
        "@id(\"add-d\") @mode(\"live\")\npermit (principal, action == Cpt::Action::\"new\", resource == Cpt::Compartment::\"company-d\");\n",
    );
    let (ok, _, err) = t.cpt(&["new", "company-e"]);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    let (ok, _, err) = t.cpt(&["new", "company-d"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.cpt(&["autonomy", "show"]);
    assert!(ok && out.contains("autonomy.cedar (add-d)"), "{out}{err}");
}
