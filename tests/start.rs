//! `cpt do`: what a person wants done, planned from the shelf, shown, and done once they say
//! yes to that plan; a program needs the person's rules for each step, a session has none.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use cpt::start::{self, Ask, Env};
use tree::Tree;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Answers each message as Claude Code does, writing the artifacts it is asked for.
#[cfg(unix)]
const AGENT: &str = r##"#!/usr/bin/env python3
import json, os, re, sys
if "--version" in sys.argv:
    print("2.1.0 (Claude Code)")
    sys.exit()
print(json.dumps({"type": "system", "subtype": "init", "session_id": "s1"}), flush=True)
for line in sys.stdin:
    text = json.dumps(json.loads(line)["message"]["content"], ensure_ascii=False)
    for p in re.findall(r"the file (\S+?\.md)", text):
        os.makedirs(os.path.dirname(p), exist_ok=True)
        open(p, "w").write("# draft\n")
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "done", "session_id": "s1"}), flush=True)
"##;

/// A PATH with the stand-in agent and what it runs with, and no agent of this machine.
#[cfg(unix)]
fn only_agent(base: &Path) -> std::ffi::OsString {
    let bin = base.join("bin");
    if !bin.join("claude").exists() {
        tree::program(&bin.join("claude"), AGENT);
        let python = cpt_client::platform::find_on("python3", &std::env::var_os("PATH").unwrap()).unwrap();
        std::os::unix::fs::symlink(python, bin.join("python3")).unwrap();
    }
    std::env::join_paths([bin, "/usr/bin".into(), "/bin".into()]).unwrap()
}

/// The tree of `t` with the agent on PATH; `person`: with the person's grant.
#[cfg(unix)]
fn cpt_do(t: &Tree, person: bool, args: &[&str]) -> (Option<i32>, Value, String) {
    let path = only_agent(&t.base);
    let mut c = t.cpt("");
    c.arg("do").args(args).env("PATH", path).env("HOME", &t.base).env("CPT_SHELF", repo()).env("CPT_CLAUDE", t.base.join("bin/claude")).stdin(Stdio::null());
    if person {
        c.env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root));
    }
    let o = c.output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
    if !v.is_null() {
        schema::validate(&repo().join("schemas/cpt.do-1.schema.json"), &v);
    }
    (o.status.code(), v, String::from_utf8_lossy(&o.stderr).into_owned())
}

fn env(t: &Tree, root: Option<&Path>) -> Env {
    Env {
        root: root.map(Path::to_path_buf),
        cwd: root.unwrap_or(&t.base).to_path_buf(),
        home: t.base.clone(),
        config: t.config.clone(),
        state: t.state.clone(),
        exe: None,
        shelves: vec![repo()],
        ja: true,
    }
}

fn ask(what: &str) -> Ask {
    Ask { what: what.into(), ..Default::default() }
}

#[test]
fn handover_alone_does_not_mean_a_customer_is_leaving() {
    let (tasks, _) = start::shelf(&[repo()]);
    for goal in ["前回の調査を別のAIに引き継ぎ、根拠を確認して改善案を提出する", "担当者の引継ぎ", "引き渡し", "research handover", "customer leaves a review"]
    {
        assert!(start::matching(&tasks, goal).is_empty(), "{goal}");
    }
    for (goal, expected) in [
        ("契約終了の引き継ぎ", "customer-offboarding"),
        ("review contract termination clause", "contract-review"),
        ("契約の終了条項を確認", "contract-review"),
        ("契約終了条項を確認", "contract-review"),
        ("contract termination handover", "customer-offboarding"),
        ("成果物の引き渡し", "deliverable-factory"),
        ("handover when a customer leaves", "customer-offboarding"),
        ("CPTの改善提案書を作る", "report-writing"),
        ("利用者インタビュー要約", "report-writing"),
        ("CPTの利用者インタビューを要約する", "report-writing"),
        ("draft an improvement proposal", "report-writing"),
    ] {
        let found: Vec<_> = start::matching(&tasks, goal).iter().map(|t| t.id.as_str()).collect();
        assert_eq!(found, [expected], "{goal}");
    }
}

#[test]
fn every_entry_of_the_shelf_holds_and_can_do_what_it_says() {
    let (tasks, problems) = start::shelf(&[repo()]);
    assert!(problems.is_empty(), "{problems:?}");
    let entries = ["kits", "projects"].iter().flat_map(|d| fs::read_dir(repo().join(d)).unwrap().flatten()).filter(|e| e.path().join(start::FILE).is_file());
    assert_eq!(tasks.len(), entries.count());
    // Every kit is on it: a kit nobody can find by asking is one only its author can use.
    for k in fs::read_dir(repo().join("kits")).unwrap().flatten().filter(|e| e.path().join("kit.toml").is_file()) {
        assert!(k.path().join(start::FILE).is_file(), "{}: no {}", k.path().display(), start::FILE);
    }
    for t in &tasks {
        let text = fs::read_to_string(t.dir.join(start::FILE)).unwrap();
        let doc: toml::Value = toml::from_str(&text).unwrap();
        schema::validate(&repo().join("schemas/cpt.start-1.schema.json"), &serde_json::to_value(doc).unwrap());
        // Its own title finds it, in both languages.
        for title in [&t.entry.title.ja, &t.entry.title.en] {
            let found: Vec<&str> = start::matching(&tasks, title).iter().map(|x| x.id.as_str()).collect();
            assert_eq!(found, [t.id.as_str()], "{title}");
        }
        assert!(t.dir.join("README.md").is_file(), "{}", t.id);
        let Some(input) = &t.entry.input else { continue };
        // What starts at once needs nothing but what its kit brings.
        let (kit, _) = cpt::kit::load(&t.dir).unwrap();
        assert!(kit.request.connections.is_none() && kit.request.autonomy.is_none(), "{}", t.id);
        let label: toml::Table = toml::from_str(kit.request.label.as_deref().unwrap()).unwrap();
        assert_eq!(label["intake"][&input.source]["kind"].as_str(), Some("drop"), "{}", t.id);
        assert!(label["recipe"].as_table().unwrap().values().any(|r| r["on"].as_array().unwrap().iter().any(|o| o.as_str() == Some(&input.source))));
        for (kind, f) in &t.entry.starter {
            assert_eq!(&cpt::defs::check(&fs::read_to_string(t.dir.join(f)).unwrap()).unwrap().kind, kind);
        }
        for (kind, r) in kit.requires.iter().flatten() {
            let required = r.need == cpt::kit::Need::Required;
            assert!(!required || t.entry.starter.contains_key(kind), "{}: no starter for {kind}", t.id);
        }
    }
}

#[test]
fn words_choose_a_task_and_what_is_unclear_is_asked() {
    let (tasks, _) = start::shelf(&[repo()]);
    let ids = |w: &str| start::matching(&tasks, w).iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids("昨日の会議の議事録を作って"), ["meeting-minutes"]);
    assert_eq!(ids("Please review this contract"), ["contract-review"]);
    assert_eq!(ids("お客様への返信を書いて"), ["inbox-triage"]);
    assert_eq!(ids("提案書を作りたい"), ["deliverable-factory"]);
    assert_eq!(ids("カメラで撮影したい"), ["playground"]);
    assert_eq!(ids("camera snapshot"), ["playground"]);
    // A word inside another word is not it.
    assert!(ids("inboxes and subcontractors").is_empty());
    assert!(ids("").is_empty());
    let t = Tree::new();
    let p = start::plan(&env(&t, Some(&t.root)), &ask("なにか")).unwrap();
    assert_eq!((p.stage(), p.sha256()), ("choose", None));
    assert_eq!(p.answer["tasks"].as_array().unwrap().len(), tasks.len());
    assert_eq!(p.answer["tasks"][0]["starts_here"], true);
    assert!(p.answer["message"].as_str().unwrap().contains("特定できません"));
    assert!(p.answer["message"].as_str().unwrap().contains("cpt work list --compartment"));
    let mut e = env(&t, Some(&t.root));
    e.ja = false;
    let english = start::plan(&e, &ask("improve CPT")).unwrap();
    assert_eq!(english.stage(), "choose");
    assert!(english.answer["message"].as_str().unwrap().contains("how will you check it"));
    // Planning wrote nothing.
    assert_eq!(fs::read_dir(&t.root).unwrap().count(), 1);
}

#[test]
fn an_output_detail_must_not_silently_route_a_file_to_setup() {
    let t = Tree::new();
    let e = env(&t, None);
    let mut a = ask("議事録に決定事項だけを英語でまとめて");
    assert_eq!(start::plan(&e, &a).unwrap().answer["task"]["task"], "decision-conformance");
    a.file = Some(t.base.join("unread.txt"));
    let p = start::plan(&e, &a).unwrap();
    assert_eq!((p.stage(), p.sha256()), ("choose", None));
    assert_eq!(p.answer["tasks"][0]["task"], "meeting-minutes");
    assert_eq!(p.answer["tasks"][1]["task"], "decision-conformance");
    assert!(p.answer["message"].as_str().unwrap().contains("ファイル"));
    a.task = Some("decision-conformance".into());
    assert_eq!(start::plan(&e, &a).unwrap().stage(), "setup");
    a.task = None;
    // A launchable program can start immediately but cannot take the attachment.
    a.what = "console 議事録".into();
    let p = start::plan(&e, &a).unwrap();
    assert_eq!(p.answer["tasks"][0]["task"], "meeting-minutes");
    assert_eq!(p.answer["tasks"][1]["task"], "console");
    a.what = "決定事項を確かめたい".into();
    assert_eq!(start::plan(&e, &a).unwrap().stage(), "setup");
}

#[test]
fn an_entry_that_does_not_hold_is_said_and_the_rest_stays() {
    let t = Tree::new();
    let good = "schema = \"cpt.start/1\"\ntitle = { ja = \"a\", en = \"a\" }\ngives = { ja = \"a\", en = \"a\" }\nwords = [\"alpha\"]\nsetup = { ja = \"s\", en = \"s\" }\n";
    t.write("kits/good/start.toml", good);
    for (name, text) in [
        ("extra", format!("{good}color = \"red\"\n")),
        ("version", good.replace("start/1", "start/9")),
        ("nothing", good.replace("setup = { ja = \"s\", en = \"s\" }\n", "")),
        ("control", good.replace("ja = \"s\"", "ja = \"s\\u001b[2J\"")),
        ("program", format!("{good}[program]\nname = \"../evil\"\ninstall = \"x\"\n")),
        ("outside", format!("{good}[starter]\n\"cpt.a/1\" = \"../../x.toml\"\n")),
    ] {
        t.write(&format!("kits/{name}/start.toml"), &text);
    }
    let (tasks, problems) = start::shelf(std::slice::from_ref(&t.root));
    assert_eq!(tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["good"]);
    assert_eq!(problems.len(), 6, "{problems:?}");
}

#[test]
fn a_folder_that_is_not_cpts_is_not_taken_over() {
    let t = Tree::new();
    fs::create_dir_all(t.base.join("cpt")).unwrap();
    fs::write(t.base.join("cpt/mine.txt"), "x").unwrap();
    let e = start::plan(&env(&t, None), &ask("議事録")).err().unwrap();
    assert!(e.message.contains("is not cpt's"), "{e}");
    assert!(!t.base.join("cpt/.cpt-root.toml").exists());
}

#[cfg(unix)]
#[test]
fn one_yes_sets_everything_up_and_starts_the_work() {
    let t = Tree::new();
    fs::write(t.base.join("会議.txt"), "10:00 山田 来週金曜までに見積を出します。\n").unwrap();
    // A change the person has not looked at waits before cpt do, and still does after it.
    let status = |t: &Tree| -> Value { serde_json::from_slice(&t.cpt("").args(["ext", "status"]).output().unwrap().stdout).unwrap() };
    status(&t);
    tree::w(&t.config.join("ext/other.toml"), "name = \"other\"\n");
    let file = t.base.join("会議.txt");
    let asked = ["議事録を作って", "--file", file.to_str().unwrap()];
    let (code, plan, err) = cpt_do(&t, true, &asked);
    assert_eq!((code, plan["stage"].as_str()), (Some(0), Some("ready")), "{plan} {err}");
    let steps: Vec<&str> = plan["will"].as_array().unwrap().iter().map(|s| s["step"].as_str().unwrap()).collect();
    assert_eq!(steps, ["common", "compartment", "kit", "label", "define", "give", "run"]);
    assert!(!t.root.join("my-work").exists() && !t.config.join("kits").exists(), "a plan writes nothing");
    assert!(plan["notes"].to_string().contains("ext/other.toml"), "what else waits is said: {plan}");
    let sha = plan["plan_sha256"].as_str().unwrap().to_owned();

    // Not the plan that was shown: another file, or none that was ever shown.
    let (code, _, err) = cpt_do(&t, true, &["議事録を作って", "--file", file.to_str().unwrap(), "--apply", &"0".repeat(64)]);
    assert!(code != Some(0) && err.contains("not the plan"), "{err}");
    let before = fs::read_to_string(&file).unwrap();
    fs::write(&file, "10:00 別の内容\n").unwrap();
    let (code, _, err) = cpt_do(&t, true, &[&asked[..], &["--apply", &sha]].concat());
    assert!(code != Some(0) && err.contains("not the plan"), "{err}");
    assert!(!t.root.join("my-work").exists());
    fs::write(&file, before).unwrap();

    // The pending change stops agents, as anywhere; what was prepared stays, only that waits.
    let (code, done, err) = cpt_do(&t, true, &[&asked[..], &["--apply", &sha, "--no-run"]].concat());
    assert_eq!((code, done["stage"].as_str()), (Some(0), Some("started")), "{done} {err}");
    assert_eq!((done["works"].as_array().map(Vec::len), &done["works"][0]["due"]), (Some(1), &json!(true)), "{done}");
    let st = status(&t);
    assert_eq!(st["accepted"], false, "{st}");
    let files: Value = serde_json::from_slice(&t.cpt("").args(["ext", "files"]).output().unwrap().stdout).unwrap();
    for f in files["items"].as_array().unwrap() {
        let seen = f["state"] == "accepted" || f["state"] == "absent";
        assert_eq!(seen, f["file"] != "ext/other.toml", "{f}");
    }
    fs::remove_file(t.config.join("ext/other.toml")).unwrap();

    // Asked again: the same item, the same work, and this time its agent writes the draft.
    let (_, again, _) = cpt_do(&t, true, &asked);
    let steps: Vec<&str> = again["will"].as_array().unwrap().iter().map(|s| s["step"].as_str().unwrap()).collect();
    assert_eq!(steps, ["give", "run"]);
    let (code, done, err) = cpt_do(&t, true, &[&asked[..], &["--apply", again["plan_sha256"].as_str().unwrap()]].concat());
    assert_eq!(code, Some(0), "{done} {err}");
    assert_eq!((done["works"].as_array().map(Vec::len), done["works"][0]["status"].as_str()), (Some(1), Some("delivered")), "{done}");
    assert_eq!(fs::read_to_string(done["works"][0]["artifacts"][0].as_str().unwrap()).unwrap(), "# draft\n");
    assert_eq!(done["source"], "transcripts");
    assert_eq!(done["handoffs"][0]["to"], "action-tracker");
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert!(!audit.contains("山田"), "what was given is not in the record");
}

#[cfg(unix)]
#[test]
fn reports_and_deliverables_share_a_compartment_and_keep_distinct_intakes() {
    let t = Tree::new();
    let go = |args: &[&str]| -> Value {
        let (_, p, e) = cpt_do(&t, true, args);
        assert_eq!(p["stage"], "ready", "{p} {e}");
        let (code, d, e) = cpt_do(&t, true, &[args, &["--no-run", "--apply", p["plan_sha256"].as_str().unwrap()]].concat());
        assert_eq!(code, Some(0), "{d} {e}");
        d
    };
    // Words alone are the brief.
    let d = go(&["進捗報告の資料を作って。読み手は部長、見積は完了"]);
    let item = fs::read_dir(t.root.join("my-work/inbox/briefs")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read_to_string(item).unwrap(), "進捗報告の資料を作って。読み手は部長、見積は完了");
    assert_eq!(d["works"].as_array().unwrap().len(), 1);
    let d = go(&["提案書を作って"]);
    assert_eq!(d["compartment"], "my-work");
    assert_eq!(d["works"].as_array().unwrap().len(), 1);
    assert!(d["works"][0]["artifacts"][0].as_str().unwrap().contains("deliverables/"));
    let again = go(&["提案書を作って"]);
    assert_eq!(again["works"], d["works"]);
    let report = go(&["進捗報告の資料を作って。次の報告"]);
    assert_eq!(report["works"].as_array().unwrap().len(), 1);
    assert!(report["works"][0]["artifacts"][0].as_str().unwrap().contains("reports/"));
    t.label("other", "other", "");
    // Two compartments now: whose work it is is asked, never guessed.
    let (_, p, _) = cpt_do(&t, true, &["議事録", "--file", "x.txt"]);
    assert_eq!((p["stage"].as_str(), p["compartments"].as_array().map(Vec::len)), (Some("where"), Some(2)), "{p}");
    // What the person changed in a definition or a role is theirs, not a conflict.
    let label = t.root.join("my-work/.label.toml");
    fs::write(&label, fs::read_to_string(&label).unwrap().replace("daily = 5", "daily = 2")).unwrap();
    let (_, p, _) = cpt_do(&t, true, &["会議資料を作って", "--compartment", "my-work"]);
    assert_eq!(p["stage"], "ready", "{p}");
    assert!(p["will"].as_array().unwrap().iter().all(|s| s["step"] != "label"), "{p}");
}

#[cfg(unix)]
#[test]
fn an_explicit_ai_must_match_the_planned_destination() {
    let t = Tree::new();
    t.label("common", "common", "").label("b", "b", r#"allow = ["claude", "codex"]"#);
    let (code, p, err) = cpt_do(&t, false, &["進捗報告の資料を作って", "--llm", "codex"]);
    assert_eq!(code, Some(1), "{p} {err}");
    assert!(p.get("plan_sha256").is_none());
    assert!(err.contains("claude") && err.contains("codex"), "{err}");
    let (_, p, err) = cpt_do(&t, false, &["進捗報告の資料を作って", "--llm", "claude"]);
    assert_eq!(p["llm"], "claude", "{p} {err}");
}

#[cfg(unix)]
#[test]
fn a_program_needs_the_persons_rules_and_a_session_never_asks() {
    let t = Tree::new();
    t.label("common", "common", "").label("b", "b", "allow = [\"claude\"]\n");
    let args = ["進捗報告の資料を作って", "--no-run"];
    let (_, p, e) = cpt_do(&t, false, &args);
    assert_eq!(p["stage"], "ready", "{p} {e}");
    let apply = [&args[..], &["--apply", p["plan_sha256"].as_str().unwrap()]].concat();
    let (code, _, err) = cpt_do(&t, false, &apply);
    assert!(code != Some(0) && err.contains("accepts what a kit installed"), "{err}");
    assert!(!fs::read_to_string(t.root.join("b/.label.toml")).unwrap().contains("recipe"));
    // With a live rule for each step, the same program finishes it.
    let files: Value = serde_json::from_slice(&t.cpt("").args(["ext", "files"]).output().unwrap().stdout).unwrap();
    let kit: Vec<&str> =
        files["items"].as_array().unwrap().iter().filter_map(|f| f["file"].as_str()).filter(|f| f.starts_with("kits/report-writing/")).collect();
    let rules = format!(
        "owner = \"person:t\"\n[[rule]]\ndecision = \"config\"\nfiles = {}\nmode = \"live\"\n\
         [[rule]]\ndecision = \"label\"\ncompartment = \"b\"\nwhat = [\"widen\"]\nmode = \"live\"\n\
         [[rule]]\ndecision = \"define\"\ncompartment = \"b\"\nmode = \"live\"\n",
        json!(kit)
    );
    fs::write(t.config.join("autonomy.toml"), rules).unwrap();
    // The kit was placed and waits to be accepted: that is what is left of it to do.
    let (_, p, e) = cpt_do(&t, false, &args);
    assert_eq!((p["stage"].as_str(), p["will"][0]["step"].as_str()), (Some("ready"), Some("kit")), "{p} {e}");
    let (code, d, err) = cpt_do(&t, false, &[&args[..], &["--apply", p["plan_sha256"].as_str().unwrap()]].concat());
    assert_eq!((code, d["stage"].as_str()), (Some(0), Some("started")), "{d} {err}");
    // A session is refused before anything is read.
    let o = t.cpt("b").args(["do", "議事録"]).env("CPT_SESSION", "b").output().unwrap();
    assert!(!o.status.success() && o.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn what_is_given_is_read_or_said_why_not() {
    let t = Tree::new();
    t.label("common", "common", "").label("a", "a", "allow = [\"claude\"]\n").label("b", "b", "allow = [\"claude\"]\n");
    let stage = |name: &str, bytes: &[u8]| {
        fs::write(t.base.join(name), bytes).unwrap();
        let (_, v, e) = cpt_do(&t, true, &["議事録", "--compartment", "b", "--file", t.base.join(name).to_str().unwrap()]);
        (v["stage"].as_str().unwrap_or_default().to_owned(), format!("{}{e}", v["message"]))
    };
    assert_eq!(stage("a.vtt", b"WEBVTT\n\n00:01 hello\n").0, "ready");
    let (s, m) = stage("rec.m4a", b"\0\0");
    assert!(s == "input" && m.contains("文字起こし"), "{m}");
    for (n, b) in [("bin.txt", &b"\xff\xfe\x00\xd8"[..]), ("empty.txt", b"  \n"), ("big.txt", &vec![b'a'; cpt::intake::PUT_BYTES + 1])] {
        assert_eq!(stage(n, b).0, "input", "{n}");
    }
    let (_, v, _) = cpt_do(&t, true, &["議事録", "--compartment", "b"]);
    assert_eq!(v["stage"], "input");
    // Another compartment's file is not carried over by this.
    t.write("a/secret.txt", "a's\n");
    let (code, v, err) = cpt_do(&t, true, &["議事録", "--compartment", "b", "--file", t.root.join("a/secret.txt").to_str().unwrap()]);
    assert!(code != Some(0) && v.is_null() && err.contains("compartment 'a'"), "{err}");
}

/// The first use, at a terminal: no tree, no setting, one word from the person.
#[cfg(unix)]
#[test]
fn a_person_at_a_terminal_starts_from_nothing() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    fs::write(base.join("talk.txt"), "10:00 A: we ship on Friday\n").unwrap();
    // The answers given at each prompt, in order.
    let person = r#"
import os, pty, select, signal, sys, time
answers = sys.argv[1].split("|")
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[2], sys.argv[2:])
seen, new = b"", b""
end = time.time() + 60
while time.time() < end:
    if select.select([fd], [], [], 0.5)[0]:
        try:
            got = os.read(fd, 4096)
        except OSError:
            break
        if not got:
            break
        seen += got
        new += got
    if answers and new.rstrip().endswith((b":", b"]")) and new.endswith(b" "):
        os.write(fd, (answers.pop(0) + "\n").encode())
        new = b""
else:
    os.kill(pid, signal.SIGKILL)
sys.stdout.write(seen.decode(errors="replace"))
sys.exit(os.waitpid(pid, 0)[1] >> 8)
"#;
    let path = only_agent(&base);
    let run = |answers: &str, words: &[&str]| {
        let mut c = std::process::Command::new("python3");
        tree::apart(&mut c);
        let o = c
            .args(["-c", person, answers, env!("CARGO_BIN_EXE_cpt"), "do", "--lang", "en"])
            .args(words)
            .current_dir(&base)
            .env("PATH", &path)
            .env("HOME", &base)
            .env("CPT_SHELF", repo())
            .env("CPT_CLAUDE", base.join("bin/claude"))
            .env("CPT_CONFIG_DIR", base.join("config"))
            .env("CPT_STATE_DIR", base.join("state"))
            .output()
            .unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let (ok, out) = run("n", &["write the minutes", "talk.txt"]);
    assert!(ok && out.contains("Nothing was changed") && !base.join("cpt").exists(), "{out}");
    // Asked for the file it lacks, then one yes.
    let (ok, out) = run("talk.txt|y", &["write the minutes"]);
    assert!(ok && out.contains("The draft is ready"), "{out}");
    assert!(base.join("cpt/my-work/.label.toml").is_file());
}

#[test]
fn setup_remediation_for_uninstalled_kit_is_executable_end_to_end() {
    let t = Tree::new();
    let kit_dir = t.base.join("shelf/kits/conn-kit");
    fs::create_dir_all(&kit_dir).unwrap();
    fs::write(
        kit_dir.join("kit.toml"),
        "schema = \"cpt.kit/2\"\nname = \"conn-kit\"\nversion = 1\ndescription = \"Needs connections\"\n\n\
         [request]\n\
         label = \"\"\"\n[intake.notes]\nkind = \"drop\"\n\n[recipe.r]\non = [\"notes\"]\ngoal = \"Read {path}\"\nartifact = [\"work/{sid}.md\"]\n\"\"\"\n\
         connections = \"\"\"\n[svc]\nkind = \"connector\"\n\"\"\"\n",
    )
    .unwrap();
    fs::write(
        kit_dir.join("start.toml"),
        "schema = \"cpt.start/1\"\n\
         title = { ja = \"接続付き\", en = \"With connection\" }\n\
         gives = { ja = \"接続付き仕事\", en = \"Connected work\" }\n\
         words = [\"connkit\"]\n\n\
         [input]\n\
         source = \"notes\"\n\
         needs = { ja = \"メモ\", en = \"Notes\" }\n",
    )
    .unwrap();
    let mut e = env(&t, Some(&t.root));
    e.shelves = vec![t.base.join("shelf")];
    let p = start::plan(&e, &Ask { task: Some("conn-kit".into()), compartment: Some("acme".into()), ..Default::default() }).unwrap();
    assert_eq!(p.stage(), "setup");
    let msg = p.answer["message"].as_str().unwrap();
    assert!(msg.contains("cpt new acme"), "{msg}");
    assert!(msg.contains("cpt kit install "), "{msg}");
    assert!(msg.contains("cpt ext accept"), "{msg}");
    assert!(msg.contains("cpt kit adopt conn-kit --compartment acme"), "{msg}");
}

#[test]
fn planning_keeps_the_second_task_visible_without_starting_it() {
    let t = Tree::new();
    t.labels(&[("a", ""), ("b", "")]);
    let p = start::plan(&env(&t, Some(&t.root)), &ask("議事録を作って宿題を追跡して")).unwrap();
    assert_eq!(p.stage(), "where");
    assert_eq!(
        p.answer["handoffs"],
        json!([{"from":"meeting-minutes","to":"action-tracker","format":"meeting-minutes-md","mentioned":true,"requires_acceptance":true}])
    );
    assert_eq!(p.answer["handoff_chains"][0]["tasks"], json!(["meeting-minutes", "action-tracker", "report-writing"]));
    assert!(p.sha256().is_none());
    let a = start::plan(&env(&t, Some(&t.root)), &ask("宿題を追跡して")).unwrap();
    assert_eq!(a.answer["handoffs"][0]["mentioned"], false);
    let text = fs::read_to_string(repo().join("kits/meeting-minutes/start.toml")).unwrap();
    assert!(start::parse(&text.replace("meeting-minutes-md", "../outside")).is_err());
    assert!(start::parse(&text.replace("transcripts", "../outside")).is_err());
}

#[cfg(unix)]
#[test]
fn old_installed_kit_keeps_its_source_and_still_refuses_a_collision() {
    let t = Tree::new();
    t.labels(&[("a", ""), ("common", "")]);
    let dir = t.config.join("kits/deliverable-factory");
    fs::create_dir_all(&dir).unwrap();
    let now = fs::read_to_string(repo().join("kits/deliverable-factory/kit.toml")).unwrap();
    let version = now.lines().find(|l| l.starts_with("version = ")).unwrap();
    let old = now.replacen(version, "version = 1", 1).replace("deliverable-briefs", "briefs");
    fs::write(dir.join("kit.toml"), old).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let (_, p, e) = cpt_do(&t, true, &["提案書を作って"]);
    assert_eq!(p["source"], "briefs", "{p} {e}");
    let label = fs::read_to_string(repo().join("kits/report-writing/kit.toml")).unwrap();
    t.label("a", "a", &cpt::kit::parse(&label).unwrap().request.label.unwrap());
    let (_, p, e) = cpt_do(&t, true, &["提案書を作って"]);
    assert_eq!(p["stage"], "conflict", "{p} {e}");
    assert!(p.get("plan_sha256").is_none());
    let v: Value = serde_json::from_slice(&t.cpt("a").arg("guide").output().unwrap().stdout).unwrap();
    assert_eq!(v["kit_overview"]["kits"][0]["conflicting_sources"], json!(["briefs"]));
}

#[cfg(unix)]
#[test]
fn llm_preview_do_and_guarded_apply_agree() {
    let t = Tree::new();
    let policy = "allow=['web']\n[llms]\ndiscovery='auto'\nadoption='all-eligible'\nselection='auto'\nnames=['claude']\n";
    t.label("common", "common", "").label("b", "b", policy);
    let path = only_agent(&t.base);
    let call = |hash: Option<&str>, person: bool| {
        let mut cmd = t.cpt("");
        cmd.args(["llms", "--compartment", "b"]).env("PATH", &path).env("HOME", &t.base).stdin(Stdio::null());
        if let Some(h) = hash {
            cmd.args(["--apply", h]);
        }
        if person {
            cmd.env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root));
        }
        let o = cmd.output().unwrap();
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).into_owned());
        }
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        schema::validate(&repo().join("schemas/cpt.llm-adoption-1.schema.json"), &v);
        Ok(v)
    };
    let preview = call(None, false).unwrap();
    assert_eq!(preview["add"], json!(["claude"]), "{preview}");
    let (_, do_plan, err) = cpt_do(&t, false, &["進捗報告の資料を作って"]);
    assert_eq!(do_plan["pin_llm"], true);
    assert_eq!(do_plan["adopt_llms"], preview["add"], "{do_plan} {err}");
    let hash = preview["plan_sha256"].as_str();
    assert!(call(hash, false).is_err());
    assert_eq!(cpt::label::read(&t.root.join("b")).unwrap().allow, ["web"]);
    t.label("b", "b", &format!("{policy}# concurrent edit\n"));
    assert!(call(hash, true).unwrap_err().contains("changed"));
    let fresh = call(None, false).unwrap();
    tree::w(&t.config.join("autonomy.toml"), "owner='person:t'\n[[rule]]\ndecision='label'\ncompartment='b'\nwhat=['widen']\nmode='live'\n");
    assert_eq!(call(fresh["plan_sha256"].as_str(), false).unwrap()["changed"], true);
    assert_eq!(cpt::label::read(&t.root.join("b")).unwrap().allow, ["web", "claude"]);
    assert_eq!(call(None, false).unwrap()["add"], json!([]));
}

#[cfg(unix)]
#[test]
fn an_empty_adoption_ceiling_never_falls_back_to_the_only_agent() {
    let t = Tree::new();
    t.label("common", "common", "").label("b", "b", "[llms]\nadoption='local-only'\nnames=[]\n");
    let (_, plan, err) = cpt_do(&t, false, &["進捗報告の資料を作って", "--llm", "claude"]);
    assert_eq!(plan["stage"], "llm", "{plan} {err}");
    assert_eq!(plan["llms"], json!([]));
    assert!(plan["message"].as_str().unwrap().contains("cpt llms --compartment b"));
    assert!(plan.get("plan_sha256").is_none());
}
