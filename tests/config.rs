//! `cpt config get|put`: a program on cpt changes the operator's files through cpt, which
//! takes only its governed files, checks each text as it reads that file, writes it whole,
//! and leaves it for the person's `cpt ext accept`.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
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
        for (p, text) in [(root.join(cpt::ROOT_FILE), ""), (root.join("b/.label.toml"), "compartment = \"company-b\"\n"), (config.join("connections.toml"), "")]
        {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fs::create_dir_all(&state).unwrap();
        T { _tmp: tmp, root, state, config }
    }

    /// `cpt <args>` with `input` on its standard input: success, its JSON answer or error line, exit code.
    fn cpt(&self, args: &[&str], input: Option<&Value>, session: Option<&str>) -> (bool, Value, i32) {
        let mut c = tree::cpt();
        c.args(args)
            .current_dir(&self.root)
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        }
        let mut child = c.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        if let Some(i) = input {
            stdin.write_all(i.to_string().as_bytes()).unwrap();
        }
        drop(stdin);
        let out = child.wait_with_output().unwrap();
        let text = if out.status.success() { out.stdout } else { out.stderr };
        let text = String::from_utf8_lossy(&text);
        let v = serde_json::from_str::<Value>(&text)
            .ok()
            .or_else(|| text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).next_back())
            .unwrap_or(Value::Null);
        (out.status.success(), v, out.status.code().unwrap_or(-1))
    }

    fn put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> (bool, Value, i32) {
        let mut r = json!({ "schema": "cpt.config-put/1", "file": file, "text": text });
        if let Some(s) = if_sha256 {
            r["if_sha256"] = json!(s);
        }
        self.cpt(&["config", "put"], Some(&r), None)
    }
}

#[test]
fn a_governed_file_is_read_and_written_whole_and_waits_for_the_person() {
    let t = T::new();
    let (ok, v, _) = t.cpt(&["ext", "status"], None, None);
    assert!(ok, "{v}");
    let (ok, v, _) = t.cpt(&["config", "get", "models.toml"], None, None);
    assert!(ok, "{v}");
    assert_eq!((v["schema"].as_str(), v["exists"].as_bool()), (Some("cpt.config-get/1"), Some(false)));

    let text = "[model.\"m\"]\ncontext = 200000\n";
    let (ok, v, _) = t.put("models.toml", text, Some(""));
    assert!(ok, "{v}");
    assert_eq!(v["schema"], "cpt.config-put/1");
    assert_eq!(fs::read_to_string(t.config.join("models.toml")).unwrap(), text);
    let (_, got, _) = t.cpt(&["config", "get", "models.toml"], None, None);
    assert_eq!((got["text"].as_str(), got["sha256"].as_str()), (Some(text), v["sha256"].as_str()));

    // Written is not accepted: the person still looks and accepts.
    let (_, status, _) = t.cpt(&["ext", "status"], None, None);
    assert!(status.to_string().contains("models.toml"), "{status}");

    // A file of a governed folder, made where it belongs.
    let (ok, v, _) = t.put("ext/console/panels/p.json", "{\"title\":\"P\"}\n", None);
    assert!(ok, "{v}");
    assert!(t.config.join("ext/console/panels/p.json").is_file());
}

#[test]
fn a_text_cpt_would_not_read_is_not_written() {
    let t = T::new();
    let before = fs::read_to_string(t.config.join("connections.toml")).unwrap();
    for (file, text) in [("connections.toml", "[x]\nkind = \"no-such-kind\"\n"), ("models.toml", "not = [toml"), ("ext/console/panels/p.json", "{not json")] {
        let (ok, v, code) = t.put(file, text, None);
        assert!(!ok, "{file}");
        assert_eq!((v["kind"].as_str(), code), (Some("usage"), 2), "{file}: {v}");
    }
    assert_eq!(fs::read_to_string(t.config.join("connections.toml")).unwrap(), before);
    assert!(!t.config.join("models.toml").exists());
}

#[test]
fn only_the_operators_files_from_an_operator_process_and_not_over_a_newer_change() {
    let t = T::new();
    for file in ["../escape.toml", "/etc/hosts", "labels.toml", "ext/accepted.json", "ext/../gate.toml"] {
        let (ok, v, code) = t.put(file, "", None);
        assert!(!ok, "{file}");
        assert_eq!((v["kind"].as_str(), code), (Some("refused"), 1), "{file}: {v}");
    }
    assert!(!t.root.parent().unwrap().join("escape.toml").exists());
    // A link on the way is refused: it could take the write elsewhere.
    let outside = t.root.parent().unwrap().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(t.config.join("ext")).unwrap();
    std::os::unix::fs::symlink(&outside, t.config.join("ext/console")).unwrap();
    let (ok, v, _) = t.put("ext/console/panels/p.json", "{}", None);
    assert!(!ok && v["kind"] == "refused", "{v}");
    assert!(!outside.join("panels").exists());

    // A session never writes them.
    let r = json!({ "schema": "cpt.config-put/1", "file": "models.toml", "text": "" });
    let (ok, v, code) = t.cpt(&["config", "put"], Some(&r), Some("r1"));
    assert!(!ok);
    assert_eq!((v["kind"].as_str(), code), (Some("people_only"), 1), "{v}");
    let (ok, _, _) = t.cpt(&["config", "get", "models.toml"], None, Some("r1"));
    assert!(!ok);

    // Read, then changed by someone else: the stale write is refused.
    assert!(t.put("models.toml", "", None).0);
    let (_, read, _) = t.cpt(&["config", "get", "models.toml"], None, None);
    assert!(t.put("models.toml", "[model.\"a\"]\ncontext = 1000\n", None).0);
    let (ok, v, code) = t.put("models.toml", "[model.\"b\"]\ncontext = 1000\n", read["sha256"].as_str());
    assert!(!ok);
    assert_eq!((v["kind"].as_str(), code), (Some("refused"), 1), "{v}");
    assert!(fs::read_to_string(t.config.join("models.toml")).unwrap().contains("\"a\""));
}

#[test]
fn the_client_reads_and_writes_through_cpt() {
    let t = T::new();
    let c = cpt_client::Cpt::new(env!("CARGO_BIN_EXE_cpt")).apart().in_dir(&t.root).env("CPT_STATE_DIR", &t.state).env("CPT_CONFIG_DIR", &t.config);
    let v = c.config_put("models.toml", "[model.\"m\"]\ncontext = 1000\n", Some("")).unwrap();
    assert_eq!(c.config_get("models.toml").unwrap()["sha256"], v["sha256"]);
    let e = c.config_put("../x.toml", "", None).unwrap_err();
    assert_eq!(e.kind, "refused");
}

/// Writers that read the same version each say what they saw: one of them writes, the others
/// are refused (the check and the write are one step), so no change is lost unseen.
#[test]
fn writers_at_once_from_the_same_version_write_once_and_the_rest_are_refused() {
    let t = std::sync::Arc::new(T::new());
    let written: Vec<bool> = (0..8)
        .map(|i| {
            let t = t.clone();
            std::thread::spawn(move || t.put("models.toml", &format!("[model.\"m{i}\"]\ncontext = 200000\n"), Some("")).0)
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    assert_eq!(written.iter().filter(|w| **w).count(), 1, "{written:?}");
}

fn events(t: &T, event: &str) -> Vec<Value> {
    cpt::audit::read(&t.root, None, None).unwrap().into_iter().filter(|e| e["event"] == event).collect()
}

/// A program's write of an operator's file is in the audit log: which file, from what to
/// what, and who asked.
#[test]
fn every_write_through_cpt_is_in_the_audit_log_with_who_and_what() {
    let t = T::new();
    let (ok, v, _) = t.put("models.toml", "[model.\"m\"]\ncontext = 200000\n", Some(""));
    assert!(ok, "{v}");
    let e = events(&t, "config-written");
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!((e[0]["file"].as_str(), e[0]["was_sha256"].as_str(), e[0]["sha256"].as_str()), (Some("models.toml"), Some(""), v["sha256"].as_str()));
    assert!(e[0]["by"].is_string());
}

/// The operator declares which files programs may not change with a forbid at the gate's
/// `config` point; cpt holds to it, and a program cannot lift it by rewriting the gate
/// (the forbid is read as it is before the write).
#[test]
fn a_forbid_at_the_gates_config_point_stops_a_programs_write_even_of_the_gate_itself() {
    let t = T::new();
    let gate = "@reason(\"the gate and the packs are mine\")\nforbid (principal, action == Cpt::Action::\"config\", resource) when { context.file == \"gate.cedar\" || context.file like \"controls/*\" };\n";
    fs::write(t.config.join("gate.cedar"), gate).unwrap();
    let (ok, v, code) = t.put("gate.cedar", "", None);
    assert!(!ok && code == 1 && v["kind"] == "gate", "{v}");
    assert_eq!(fs::read_to_string(t.config.join("gate.cedar")).unwrap(), gate);
    let (ok, v, _) = t.put("controls/x.cedar", "forbid (principal, action, resource);\n", None);
    assert!(!ok && v["kind"] == "gate", "{v}");
    assert_eq!(events(&t, "config-refused").len(), 2);
    // What it does not forbid is written.
    let (ok, v, _) = t.put("models.toml", "[model.\"m\"]\ncontext = 200000\n", None);
    assert!(ok, "{v}");
}

/// A live `config` rule the person wrote lets a program accept the files it names; without
/// one only the person does, and no rule may name the files that declare limits or grants.
#[test]
fn a_config_rule_lets_a_program_accept_the_files_it_names_and_never_the_gate() {
    let t = T::new();
    let (ok, v, _) = t.put("models.toml", "[model.\"m\"]\ncontext = 200000\n", None);
    assert!(ok, "{v}");
    let sha = v["sha256"].as_str().unwrap().to_owned();
    let (ok, v, code) = t.cpt(&["ext", "accept", "models.toml", "--sha256", &sha], None, None);
    assert!(!ok && code == 1 && v["kind"] == "people_only", "no rule, so the person: {v}");
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"config\"\nfiles = [\"models.toml\"]\nmode = \"live\"\n").unwrap();
    let (ok, v, _) = t.cpt(&["ext", "accept", "models.toml", "--sha256", &sha], None, None);
    assert!(ok, "{v}");
    assert!(v["by"].as_str().unwrap().starts_with("policy:"), "{v}");
    let (ok, v, _) = t.cpt(&["ext", "status"], None, None);
    assert!(ok && !v["changed"].to_string().contains("models.toml") && !v["added"].to_string().contains("models.toml"), "{v}");
    // A file the rule does not name stays the person's.
    let (ok, v, _) = t.put("budgets.toml", "", None);
    if ok {
        let sha = v["sha256"].as_str().unwrap().to_owned();
        let (ok, v, _) = t.cpt(&["ext", "accept", "budgets.toml", "--sha256", &sha], None, None);
        assert!(!ok && v["kind"] == "people_only", "{v}");
    }
    // The gate, the packs and the grants: never a rule's.
    for f in ["gate.cedar", "controls/", "ext/console.toml"] {
        fs::write(t.config.join("autonomy.toml"), format!("owner = \"P\"\n[[rule]]\ndecision = \"config\"\nfiles = [\"{f}\"]\nmode = \"live\"\n")).unwrap();
        assert!(cpt::autonomy::load(&t.config).unwrap_err().contains("the person accepts"), "{f}");
    }
    let (ok, v, _) = t.cpt(&["ext", "accept", "gate.cedar", "--sha256", &"0".repeat(64)], None, None);
    assert!(!ok && v["kind"] == "people_only", "{v}");
}

/// The edit form of `cpt config put` (`merge`, `remove` instead of `text`): the fragment is
/// merged into the file as it is, add-only and idempotent, with conflicts answered and never
/// overwritten — the same write, check and acceptance as the whole text.
#[test]
fn a_governed_file_is_changed_by_parts_merged_not_overwritten() {
    let t = T::new();
    let merge = |fragment: &str, remove: Value| {
        let r = json!({ "schema": "cpt.config-put/1", "file": "connections.toml", "merge": fragment, "remove": remove });
        t.cpt(&["config", "put"], Some(&r), None)
    };
    fs::write(t.config.join("connections.toml"), "# mine\n[b-sonnet]\nkind = \"llm\"\nagent = \"claude\"\nmodel = \"claude-sonnet-5-5\"\n").unwrap();

    // A fragment merges in: tables key by key, the document's comments kept.
    let (ok, v, _) = merge("[b-gpt]\nkind = \"llm\"\nagent = \"codex\"\n", json!([]));
    assert!(ok, "{v}");
    assert_eq!(v["schema"], "cpt.config-put/1");
    assert_eq!(v["conflicts"].as_array().unwrap().len(), 0, "{v}");
    let text = fs::read_to_string(t.config.join("connections.toml")).unwrap();
    assert!(text.contains("# mine") && text.contains("[b-sonnet]") && text.contains("[b-gpt]"), "{text}");
    // Idempotent: merging it again writes nothing (no second audit line either).
    let (ok, v, _) = merge("[b-gpt]\nkind = \"llm\"\nagent = \"codex\"\n", json!([]));
    assert!(ok, "{v}");
    assert_eq!(v["written"], false, "unchanged: {v}");

    // What the file already says differently is a conflict, never overwritten; the rest merges.
    let (ok, v, _) = merge("[b-sonnet]\nmodel = \"other\"\neffort = \"low\"\n", json!([]));
    assert!(ok, "{v}");
    let conflicts = v["conflicts"].as_array().unwrap();
    assert!(conflicts.iter().any(|c| c["path"] == "b-sonnet.model"), "{v}");
    let text = fs::read_to_string(t.config.join("connections.toml")).unwrap();
    assert!(text.contains("model = \"claude-sonnet-5-5\""), "not overwritten: {text}");
    assert!(text.contains("effort = \"low\""), "the rest merged: {text}");

    // Remove-then-merge is a replacement.
    let (ok, v, _) = merge("[b-sonnet]\nkind = \"llm\"\nagent = \"claude\"\nmodel = \"claude-haiku-5-5\"\n", json!([{ "path": ["b-sonnet"] }]));
    assert!(ok, "{v}");
    assert_eq!(v["conflicts"].as_array().unwrap().len(), 0, "{v}");
    let text = fs::read_to_string(t.config.join("connections.toml")).unwrap();
    assert!(text.contains("claude-haiku-5-5") && !text.contains("effort"), "{text}");

    // A merged text cpt would not read is not written.
    let before = fs::read_to_string(t.config.join("connections.toml")).unwrap();
    let (ok, v, _) = merge("[b-sonnet]\nkind = \"not-a-kind\"\n", json!([{ "path": ["b-sonnet"] }]));
    assert!(!ok, "kind is checked: {v}");
    assert_eq!(fs::read_to_string(t.config.join("connections.toml")).unwrap(), before);

    // text and the edit form together are refused; if_sha256 still applies.
    let r = json!({ "schema": "cpt.config-put/1", "file": "connections.toml", "text": "x = 1\n", "merge": "y = 1\n" });
    let (ok, v, _) = t.cpt(&["config", "put"], Some(&r), None);
    assert!(!ok, "{v}");
    let r = json!({ "schema": "cpt.config-put/1", "file": "connections.toml", "merge": "[tmp-x]\nkind = \"llm\"\nagent = \"claude\"\n", "if_sha256": "00" });
    let (ok, v, _) = t.cpt(&["config", "put"], Some(&r), None);
    assert!(!ok && v.to_string().contains("changed since it was read"), "{v}");
    assert_eq!(fs::read_to_string(t.config.join("connections.toml")).unwrap(), before);
}

/// A merge that does nothing leaves the file (and its acceptance) alone, one that may not
/// conflict writes nothing at all when it does, and a malformed part is refused, not skipped.
#[test]
fn a_merge_that_does_nothing_or_may_not_conflict_writes_nothing() {
    let t = T::new();
    let put = |file: &str, more: Value| {
        let mut r = json!({ "schema": "cpt.config-put/1", "file": file });
        r.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        t.cpt(&["config", "put"], Some(&r), None)
    };
    let file = t.config.join("connections.toml");
    let crlf = "[b-sonnet]\r\nkind = \"llm\"\r\nagent = \"claude\"\r\n";
    fs::write(&file, crlf).unwrap();
    let (ok, v, _) = put("connections.toml", json!({ "merge": "[b-sonnet]\nagent = \"claude\"\n" }));
    assert!(ok && v["written"] == false, "{v}");
    assert_eq!(v["sha256"], cpt::audit::sha256_hex(crlf.as_bytes()));
    assert_eq!(fs::read_to_string(&file).unwrap(), crlf);
    // Nothing to take from a file that is not there: none is made.
    let (ok, v, _) = put("models.toml", json!({ "remove": [{ "path": ["model", "x"] }] }));
    assert!(ok && v["written"] == false && v["state"] == "absent" && v["sha256"] == "", "{v}");
    assert!(!t.config.join("models.toml").exists());
    // if_no_conflict: all of it or nothing.
    let (ok, v, _) = put("connections.toml", json!({ "merge": "[b-sonnet]\nagent = \"codex\"\neffort = \"low\"\n", "if_no_conflict": true }));
    assert!(ok && v["written"] == false && v["conflicts"][0]["path"] == "b-sonnet.agent" && v["added"] == json!([]), "{v}");
    assert_eq!(fs::read_to_string(&file).unwrap(), crlf);
    // A merge that is no string is refused, and the removal beside it is not done.
    for bad in [json!({ "b-sonnet": {} }), json!(["x"]), json!(1)] {
        let (ok, v, _) = put("connections.toml", json!({ "merge": bad, "remove": [{ "path": ["b-sonnet"] }] }));
        assert!(!ok && v.to_string().contains("merge: a string"), "{v}");
        assert_eq!(fs::read_to_string(&file).unwrap(), crlf);
    }
}

/// The whole text still replaces a file that is not text now; nothing merges into one.
#[test]
fn a_file_that_is_not_utf8_is_replaced_whole_but_not_merged_into() {
    let t = T::new();
    let file = t.config.join("models.toml");
    fs::write(&file, b"# \x83\x82\n").unwrap();
    let text = "[model.\"x\"]\ncontext = 1000\n";
    let (ok, v, all) = t.cpt(&["config", "put"], Some(&json!({ "schema": "cpt.config-put/1", "file": "models.toml", "merge": text })), None);
    assert!(!ok && format!("{v}{all}").contains("not UTF-8"), "{v}{all}");
    let (ok, v, _) = t.cpt(&["config", "put"], Some(&json!({ "schema": "cpt.config-put/1", "file": "models.toml", "text": text })), None);
    assert!(ok && v["written"] == true, "{v}");
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}
