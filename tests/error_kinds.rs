//! Every kind of `cpt.error/1`, as the cpt command gives it: the kind set where the error is
//! raised (not read from its words), and the exit code that goes with it (1 for a refusal,
//! 2 for a command that did not work). `CPT_ERROR_FILE` gets the same line.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

impl T {
    fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (root, state, config) = (base.join("work"), base.join("state"), base.join("config"));
        for (p, text) in [
            (root.join(cpt::ROOT_FILE), ""),
            (root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n"),
            (root.join("b/x.md"), "x\n"),
            (root.join("c/.label.toml"), "compartment = \"company-c\"\n"),
            (root.join("c/y.md"), "y\n"),
            (config.join("connections.toml"), ""),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fs::create_dir_all(&state).unwrap();
        T { _tmp: tmp, root, state, config }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = tree::cpt();
        c.args(args)
            .current_dir(self.root.join("b"))
            .env_remove("CPT_ERROR_FILE")
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_CLAUDE", "/usr/bin/true")
            .stdin(Stdio::null());
        c
    }

    /// The `cpt.error/1` of a failing command, and its exit code.
    fn error(&self, args: &[&str]) -> (Value, i32) {
        let out = self.command(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?} should fail: {err}");
        (error_line(&err).unwrap_or_else(|| panic!("{args:?}: no cpt.error/1 line in {err}")), out.status.code().unwrap())
    }
}

fn error_line(text: &str) -> Option<Value> {
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["schema"] == "cpt.error/1")
}

fn assert_kind(t: &T, args: &[&str], kind: &str, code: i32) {
    let (v, got) = t.error(args);
    assert_eq!(v["kind"], kind, "{args:?}: {v}");
    assert_eq!(got, code, "{args:?}: {v}");
}

#[test]
fn the_kinds_cpt_names_are_the_schemas() {
    let schema: Value =
        serde_json::from_str(&fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.error-1.schema.json")).unwrap()).unwrap();
    let words: Vec<&str> = cpt::ErrorKind::ALL.iter().map(|k| k.word()).collect();
    let listed: Vec<&str> = schema["properties"]["kind"]["enum"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert_eq!(words, listed);
}

#[test]
fn each_kind_is_set_where_the_error_is_raised_with_its_exit_code() {
    let t = T::new();
    // usage: words cpt does not take (exit 2).
    assert_kind(&t, &["no-such-command"], "usage", 2);
    assert_kind(&t, &["work", "deliver"], "usage", 2);
    // not_found: something named that is not there (exit 2).
    assert_kind(&t, &["work", "show", "w99"], "not_found", 2);
    // refused: a request cpt turns down, here a read of another compartment's file (exit 1).
    assert_kind(&t, &["read", "--local", "../c/y.md"], "refused", 1);
    // people_only: a person's command from a program, not a person at a terminal (exit 1):
    // writing the policy, and lifting a hold no rule delegates.
    assert_kind(&t, &["autonomy", "init"], "people_only", 1);
    assert!(t.command(&["hold", "compartment:company-b", "--reason", "x"]).status().unwrap().success());
    assert_kind(&t, &["unhold", "compartment:company-b"], "people_only", 1);
    // refused too: what runs on its own while an operator's file waits for the person's
    // cpt ext accept (exit 1).
    assert!(t.command(&["run"]).status().unwrap().success(), "the first use accepts the files as they are");
    fs::write(t.config.join("connections.toml"), "# changed\n").unwrap();
    assert_kind(&t, &["run"], "refused", 1);
    // error: anything else (exit 2), e.g. an operator's file cpt cannot read.
    let t = T::new();
    fs::write(t.config.join("connections.toml"), "not = [valid\n").unwrap();
    assert_kind(&t, &["run"], "error", 2);
}

#[test]
fn a_launch_refused_by_the_budget_the_gate_or_a_broken_log_says_which() {
    // Each on a tree of its own: the first use accepts the operator's files as they are.
    // budget: a budget that cannot be kept (no price list) starts nothing (exit 1).
    let t = T::new();
    fs::write(t.config.join("budgets.toml"), "[company-b]\nmonthly = 25.0\n").unwrap();
    assert_kind(&t, &["run"], "budget", 1);
    // gate: an operator's gate that does not answer refuses the launch (exit 1).
    let t = T::new();
    fs::write(t.config.join("gate.toml"), "command = [\"/usr/bin/false\"]\npoints = [\"launch\"]\n").unwrap();
    assert_kind(&t, &["run"], "gate", 1);
    // audit_log: a log that fails verification starts nothing (exit 2).
    let t = T::new();
    let log = t.root.join(".cpt/audit.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let forged = json!({ "seq": 1, "prev": "0".repeat(64), "tool": "Read", "hash": "0".repeat(64) });
    fs::write(&log, format!("{forged}\n")).unwrap();
    assert_kind(&t, &["run"], "audit_log", 2);
}

#[test]
fn the_error_file_gets_the_same_line_and_is_not_passed_on() {
    let t = T::new();
    let file = t.state.join("error.json");
    // The caller makes it, empty (cpt_client does, 0600).
    fs::write(&file, "").unwrap();
    let out = t.command(&["work", "show", "w99"]).env("CPT_ERROR_FILE", &file).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let written: Value = serde_json::from_str(fs::read_to_string(&file).unwrap().trim()).unwrap();
    assert_eq!(written, error_line(&String::from_utf8_lossy(&out.stderr)).unwrap());
    assert_eq!(written["kind"], "not_found");
    // A command that works writes nothing there.
    fs::remove_file(&file).unwrap();
    assert!(t.command(&["work", "list"]).env("CPT_ERROR_FILE", &file).status().unwrap().success());
    assert!(!file.exists());
    // What cpt starts does not get it: an agent's own failures are not cpt's.
    let agent = t.state.join("agent.sh");
    let seen = t.state.join("seen");
    fs::write(&agent, format!("#!/bin/sh\necho \"${{CPT_ERROR_FILE:-unset}}\" > '{}'\n", seen.display())).unwrap();
    fs::set_permissions(&agent, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    assert!(t.command(&["run"]).env("CPT_ERROR_FILE", &file).env("CPT_CLAUDE", &agent).status().unwrap().success());
    assert_eq!(fs::read_to_string(&seen).unwrap().trim(), "unset");
}

/// cpt itself writes the error file, out of the hook's sight, so it writes only an empty
/// regular file the caller made: never one that does not exist, has text, or is a link.
#[test]
fn the_error_file_is_written_only_when_it_is_an_empty_file_and_not_a_link() {
    let t = T::new();
    let missing = t.state.join("missing.json");
    t.command(&["work", "show", "w99"]).env("CPT_ERROR_FILE", &missing).status().unwrap();
    assert!(!missing.exists(), "cpt makes no file");
    let kept = t.state.join("kept.md");
    fs::write(&kept, "a report").unwrap();
    t.command(&["work", "show", "w99"]).env("CPT_ERROR_FILE", &kept).status().unwrap();
    assert_eq!(fs::read_to_string(&kept).unwrap(), "a report", "a file with text is not overwritten");
    let target = t.state.join("target");
    fs::write(&target, "").unwrap();
    let link = t.state.join("link.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    t.command(&["work", "show", "w99"]).env("CPT_ERROR_FILE", &link).status().unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "", "a link is not followed");
}

/// A command only an operator process runs is `people_only` (1) from a session, like the
/// other person-or-operator checks, not an `error` that did not run.
#[test]
fn an_operator_only_command_from_a_session_is_people_only() {
    let t = T::new();
    let out = t.command(&["work", "inventory"]).env("CPT_SESSION", "company-b").output().unwrap();
    let line = error_line(&String::from_utf8_lossy(&out.stderr)).unwrap();
    assert_eq!((line["kind"].as_str(), out.status.code()), (Some("people_only"), Some(1)), "{line}");
}
