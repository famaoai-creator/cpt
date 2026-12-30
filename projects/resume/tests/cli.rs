//! `cpt-resume` against the real `cpt` binary in a temporary managed tree.
#![cfg(unix)]

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Tree {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    bin: PathBuf,
}

impl Tree {
    fn new(settings: &str) -> Option<Tree> {
        let bin = match std::env::var_os("CPT_TEST_BIN") {
            Some(p) => PathBuf::from(p).canonicalize().expect("CPT_TEST_BIN must point to cpt"),
            None => Some(Path::new(env!("CARGO_BIN_EXE_cpt-resume")).with_file_name("cpt")).filter(|p| p.is_file()).or_else(|| {
                eprintln!("skipping: cpt is not beside cpt-resume; build cpt or set CPT_TEST_BIN");
                None
            })?,
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = Tree { _tmp: tmp, base, bin };
        t.write(&format!("tree/{}", cpt_client::layout::ROOT_FILE), "");
        let label = "compartment = \"company-a\"\nallow = []\n[intake.meeting-notes]\nkind = \"drop\"\n";
        t.write(&format!("tree/company-a/{}", cpt_client::layout::LABEL_FILE), label);
        t.write("config/ext/resume.toml", settings);
        std::fs::create_dir_all(t.base.join("state")).unwrap();
        Some(t)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn comp_dir(&self) -> PathBuf {
        self.base.join("tree/company-a")
    }

    fn run(&self, program: &Path, cwd: &Path, args: &[&str], extra_env: &[(&str, &str)], stdin_bytes: Option<&[u8]>) -> (Option<i32>, String, String) {
        let mut cmd = Command::new(program);
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("CPT_")) {
            cmd.env_remove(k);
        }
        cmd.env(cpt_client::env::CONFIG_DIR, self.base.join("config")).env(cpt_client::env::STATE_DIR, self.base.join("state")).current_dir(cwd).args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.stdin(if stdin_bytes.is_some() { Stdio::piped() } else { Stdio::null() });
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(bytes) = stdin_bytes {
            child.stdin.as_mut().unwrap().write_all(bytes).unwrap();
            drop(child.stdin.take());
        }
        let out = child.wait_with_output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    }

    // Only the operator has a terminal. The extension and its children
    // must never inherit the developer's terminal when running locally.
    fn operator(&self, args: &[&str]) {
        let (code, out, err) = self.run(&self.bin, &self.comp_dir(), args, &[], None);
        assert_eq!(code, Some(1), "noninteractive {args:?}: {out}{err}");
        assert!(err.contains("people_only"), "unexpected refusal: {out}{err}");

        let wrapper = "import pty, subprocess, sys; master, terminal = pty.openpty(); sys.exit(subprocess.call(sys.argv[1:], stdin=terminal, timeout=30))";
        let mut command = vec!["-c", wrapper, self.bin.to_str().unwrap()];
        command.extend_from_slice(args);
        let (code, out, err) = self.run(Path::new("python3"), &self.comp_dir(), &command, &[], None);
        assert_eq!(code, Some(0), "operator {args:?}: {out}{err}");
    }

    fn resume(&self, cwd: &Path, args: &[&str]) -> Value {
        let mut full = args.to_vec();
        full.extend(["--cpt", self.bin.to_str().unwrap()]);
        let (code, out, err) = self.run(Path::new(env!("CARGO_BIN_EXE_cpt-resume")), cwd, &full, &[], None);
        assert_eq!(code, Some(0), "cpt-resume {args:?}: stdout={out} stderr={err}");
        serde_json::from_str(&out).unwrap()
    }

    fn resume_err(&self, cwd: &Path, args: &[&str]) -> String {
        let mut full = args.to_vec();
        full.extend(["--cpt", self.bin.to_str().unwrap()]);
        let (code, out, err) = self.run(Path::new(env!("CARGO_BIN_EXE_cpt-resume")), cwd, &full, &[], None);
        assert_ne!(code, Some(0), "expected failure for {args:?}: stdout={out}");
        err
    }

    fn ask_person_via_mcp(&self, question: &str) -> String {
        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
        });
        let call = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "ask_person", "arguments": { "question": question } }
        });
        let payload = format!("{init}\n{call}\n");
        let (code, out, err) = self.run(
            &self.bin,
            &self.comp_dir(),
            &["mcp"],
            &[(cpt_client::env::SESSION, "company-a"), (cpt_client::env::RUN, "r-test-session")],
            Some(payload.as_bytes()),
        );
        assert_eq!(code, Some(0), "mcp failed: {out}{err}");
        let lines: Vec<Value> = out.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let text = lines
            .iter()
            .find(|v| v["id"] == 2)
            .and_then(|v| v["result"]["content"][0]["text"].as_str())
            .unwrap_or_else(|| panic!("no ask_person result in {out} {err}"));
        let q = text
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
            .find(|w| w.starts_with('q') && w.len() > 1 && w[1..].chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| panic!("no question id in {text}"));
        q.to_owned()
    }
}

fn validate_against(schema_path: &str, value: &Value) {
    let raw = std::fs::read_to_string(schema_path).unwrap();
    let mut schema: Value = serde_json::from_str(&raw).unwrap();
    schema.as_object_mut().unwrap().remove("$id");
    let v = jsonschema::validator_for(&schema).unwrap();
    assert!(v.is_valid(value), "{schema_path}: {:?}", v.iter_errors(value).map(|e| e.to_string()).collect::<Vec<_>>());
}

const SETTINGS: &str = "max_per_tick = 8\nlease_seconds = 120\n[cpt]\nscopes = [\"company-a\"]\n";

#[test]
fn wait_queue_resumes_after_operator_answers_and_records_source() {
    let Some(t) = Tree::new(SETTINGS) else { return };
    let qid = t.ask_person_via_mcp("更新日と条件を教えてください");
    let w = t.resume(&t.comp_dir(), &["wait-queue", &qid, "--action", "open-work", "--goal", "回答をもとに回答案を作成", "--artifact", "work/reply.md"]);
    validate_against("schemas/cpt.resume-wait-1.schema.json", &w);
    assert_eq!(w["status"], "waiting");

    let t1 = t.resume(&t.base.join("tree"), &["tick"]);
    validate_against("schemas/cpt.resume-tick-1.schema.json", &t1);
    assert_eq!(t1["waiting"], 1);
    assert!(t1["dispatched"].as_array().unwrap().is_empty());

    t.operator(&["queue", "answer", &qid, "更新日は4月1日"]);

    let t2 = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(t2["dispatched"].as_array().unwrap().len(), 1, "{t2}");
    assert_eq!(t2["dispatched"][0]["status"], "done", "{t2}");
    let opened = t2["dispatched"][0]["opened_work"].as_str().unwrap().to_owned();
    let dref = t2["dispatched"][0]["dispatch_ref"].as_str().unwrap().to_owned();

    // Tree-root list aggregates waits and never leaks answer text.
    let list = t.resume(&t.base.join("tree"), &["list"]);
    validate_against("schemas/cpt.resume-list-1.schema.json", &list);
    assert_eq!(list["compartment"], "*");
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains("4月1日"), "answer leaked: {list}");

    // Second tick does not open a duplicate work.
    let t3 = t.resume(&t.base.join("tree"), &["tick"]);
    assert!(t3["dispatched"].as_array().unwrap().is_empty(), "{t3}");
    let (_, wout, _) = t.run(&t.bin, &t.comp_dir(), &["work", "show", &opened], &[], None);
    let wval: Value = serde_json::from_str(&wout).unwrap();
    assert_eq!(wval["status"], "open");
    // Provenance link recorded via --ref / --source-sha256.
    assert_eq!(wval["source"]["reference"], dref, "{wval}");
    assert!(wval["source"]["sha256"].as_str().is_some_and(cpt_client::is_sha256), "{wval}");
}

#[test]
fn wait_drop_expiry_and_symlink_rejection() {
    let Some(t) = Tree::new(SETTINGS) else { return };
    // Expiry cancels wait before dispatch.
    let exp = t.resume(
        &t.comp_dir(),
        &[
            "wait-drop",
            "meeting-notes",
            "exp.md",
            "--action",
            "open-work",
            "--goal",
            "期限切れ試験",
            "--artifact",
            "work/exp.md",
            "--expires-in",
            "1m",
            "--now",
            "1000",
        ],
    );
    t.write("tree/company-a/inbox/meeting-notes/exp.md", "too late");
    let t_exp = t.resume(&t.base.join("tree"), &["tick", "--now", "1061"]);
    assert_eq!(t_exp["expired"], 1, "{t_exp}");
    assert_eq!(t.resume(&t.comp_dir(), &["show", exp["id"].as_str().unwrap()])["status"], "cancelled");

    let w = t.resume(
        &t.comp_dir(),
        &["wait-drop", "meeting-notes", "renewal.md", "--action", "open-work", "--goal", "面談メモから下書き作成", "--artifact", "work/reply.md"],
    );
    let wid = w["id"].as_str().unwrap().to_owned();

    let t1 = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(t1["waiting"], 1);

    // Symlink must be refused (wait becomes blocked).
    t.write("outside.md", "secret");
    std::fs::create_dir_all(t.comp_dir().join("inbox/meeting-notes")).unwrap();
    std::os::unix::fs::symlink(t.base.join("outside.md"), t.comp_dir().join("inbox/meeting-notes/renewal.md")).unwrap();
    let t_sym = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(t_sym["blocked"], 1, "{t_sym}");
    let shown = t.resume(&t.comp_dir(), &["show", &wid]);
    assert_eq!(shown["status"], "blocked");
    let _ = t.resume(&t.comp_dir(), &["cancel", &wid, "--reason", "replace symlink"]);

    // Real drop file succeeds.
    std::fs::remove_file(t.comp_dir().join("inbox/meeting-notes/renewal.md")).unwrap();
    t.write("tree/company-a/inbox/meeting-notes/renewal.md", "面談結果: 継続合意");
    let w2 = t.resume(
        &t.comp_dir(),
        &["wait-drop", "meeting-notes", "renewal.md", "--action", "open-work", "--goal", "面談メモから下書き作成", "--artifact", "work/reply.md"],
    );
    let t2 = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(t2["dispatched"].as_array().unwrap().len(), 1, "{t2}");
    let shown2 = t.resume(&t.comp_dir(), &["show", w2["id"].as_str().unwrap()]);
    assert_eq!(shown2["status"], "done", "{shown2}");
    assert!(shown2["trigger_summary"]["drop_sha256"].as_str().is_some());
    assert!(!shown2.to_string().contains("継続合意"), "drop content leaked: {shown2}");
}

#[test]
fn wait_work_accepted_triggers_follow_up_work() {
    let Some(t) = Tree::new(SETTINGS) else { return };
    let (code, out, err) = t.run(&t.bin, &t.comp_dir(), &["work", "open", "--goal", "前段の調査", "--ask", "調査結果を確認したか"], &[], None);
    assert_eq!(code, Some(0), "work open failed: {out}{err}");
    let w1 = serde_json::from_str::<Value>(&out).unwrap()["work"].as_str().unwrap().to_owned();

    let wait = t.resume(&t.comp_dir(), &["wait-work", &w1, "--action", "open-work", "--goal", "後続の回答案作成", "--artifact", "work/reply.md"]);
    assert_eq!(wait["status"], "waiting");

    let dl = t.run(&t.bin, &t.comp_dir(), &["work", "deliver", &w1], &[], None);
    assert_eq!(dl.0, Some(0), "deliver failed: {}{}", dl.1, dl.2);

    let t1 = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(t1["waiting"], 1, "{t1}");

    t.operator(&["work", "review", &w1, "--answer", "0=yes", "--verdict", "accept"]);

    let t2 = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(t2["dispatched"].as_array().unwrap().len(), 1, "{t2}");
    assert_eq!(t2["dispatched"][0]["status"], "done", "{t2}");

    let t3 = t.resume(&t.base.join("tree"), &["tick"]);
    assert!(t3["dispatched"].as_array().unwrap().is_empty(), "{t3}");
}

#[test]
fn hold_cancel_panel_actions_and_check_settings() {
    let Some(t) = Tree::new(SETTINGS) else { return };
    let settings = t.resume(&t.base.join("tree"), &["check-settings"]);
    validate_against("schemas/cpt.resume-settings-1.schema.json", &settings);
    assert_eq!(settings["ok"], true);
    assert_eq!(settings["max_per_tick"], 8);

    // Extra positional argument rejected.
    assert!(!t.resume_err(&t.base.join("tree"), &["check-settings", "extra"]).is_empty());

    let w = t.resume(&t.comp_dir(), &["wait-drop", "meeting-notes", "held.md", "--action", "open-work", "--goal", "保留試験", "--artifact", "work/held.md"]);
    let wid = w["id"].as_str().unwrap().to_owned();
    t.write("tree/company-a/inbox/meeting-notes/held.md", "memo");
    assert_eq!(t.run(&t.bin, &t.comp_dir(), &["hold", "ext:resume/company-a", "--reason", "pause"], &[], None).0, Some(0));

    let th = t.resume(&t.base.join("tree"), &["tick"]);
    assert_eq!(th["skipped_held"], json!(["company-a"]), "{th}");
    assert_eq!(th["waiting"], 1);
    assert!(th["dispatched"].as_array().unwrap().is_empty());

    // Panel outputs strict View::Table format.
    let req = json!({ "schema": "cpt.panel-request/1", "panel": "resume", "locale": "ja" }).to_string();
    let (code, pout, perr) =
        t.run(Path::new(env!("CARGO_BIN_EXE_cpt-resume")), &t.base.join("tree"), &["panel", "--cpt", t.bin.to_str().unwrap()], &[], Some(req.as_bytes()));
    assert_eq!(code, Some(0), "panel failed: {pout}{perr}");
    let panel_val: Value = serde_json::from_str(&pout).unwrap();
    validate_against("../console/schemas/cpt.panel-1.schema.json", &panel_val);
    assert_eq!(panel_val["badge"], 1);
    assert_eq!(panel_val["view"]["rows"][0]["key"], format!("company-a:{wid}"));
    assert_eq!(panel_val["view"]["rows"][0]["cells"]["status"], "待ち");

    // Interactive panel cancel action cancels the wait and clears the badge.
    let cancel_req = json!({
        "schema": "cpt.panel-request/1",
        "panel": "resume",
        "locale": "ja",
        "action": { "name": format!("cancel:company-a:{wid}"), "input": {} }
    })
    .to_string();
    let (code, pout2, perr2) = t.run(
        Path::new(env!("CARGO_BIN_EXE_cpt-resume")),
        &t.base.join("tree"),
        &["panel", "--cpt", t.bin.to_str().unwrap()],
        &[],
        Some(cancel_req.as_bytes()),
    );
    assert_eq!(code, Some(0), "panel cancel failed: {pout2}{perr2}");
    let panel_after: Value = serde_json::from_str(&pout2).unwrap();
    assert_eq!(panel_after["badge"], 0);
    assert_eq!(panel_after["view"]["rows"][0]["cells"]["status"], "取消");
    assert!(!t.resume_err(&t.comp_dir(), &["cancel", &wid]).is_empty());
}
