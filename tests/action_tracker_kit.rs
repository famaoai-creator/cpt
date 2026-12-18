//! The action-tracker kit (kits/action-tracker): it checks as a cpt.kit/2 kit, asks for one
//! follow-up Work, needs the compartment's action policy, and its program keeps a ledger of
//! the minutes' action items and open questions (stable ids, never deleted, closed only by
//! the policy's rule or a person) and puts one follow-up bundle a series and day.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/action-tracker")
}

const FOLLOWUPS: &str = "\n[intake.followups]\nkind = \"drop\"\n";

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
    /// The compartment folder (example-co) and the operator's ledger, outside the tree.
    folder: PathBuf,
    ledger: PathBuf,
}

impl T {
    /// A tree whose compartment example-co (folder b) has the label `rest` and the kit's
    /// example policy, and the kit's two example minutes in work/minutes/.
    fn new(rest: &str) -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        for d in [root.join("common"), root.join("b/work/minutes"), config.clone(), state.clone(), base.join("op")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
        fs::write(root.join("b/.label.toml"), format!("compartment = \"example-co\"\n{rest}")).unwrap();
        for f in ["2026-01-15-weekly.md", "2026-01-22-weekly.md"] {
            fs::copy(kit_dir().join("examples/minutes").join(f), root.join("b/work/minutes").join(f)).unwrap();
        }
        let c = cpt::CompartmentId::new("example-co").unwrap();
        let policy = fs::read_to_string(kit_dir().join("examples/action-policy.toml")).unwrap();
        cpt::defs::put(&root, &c, &policy, cpt::defs::Put::Add, "person:me").unwrap();
        let folder = root.join("b");
        let ledger = base.join("op/ledger.json");
        T { _t: t, base, root, config, state, folder, ledger }
    }

    fn env(&self, c: &mut Command) {
        c.stdin(Stdio::null()).env("HOME", &self.base).env("CPT_CONFIG_DIR", &self.config).env("CPT_STATE_DIR", &self.state);
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let mut c = tree::cpt();
        c.args(args).current_dir(&self.root);
        self.env(&mut c);
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// The compartment's policy as `cpt def show` prints it, in a file (how the program takes it).
    fn policy(&self) -> String {
        let (ok, v, all) = self.cpt(&["def", "show", "example-co", "cpt.action-policy/1", "default"]);
        assert!(ok, "{all}");
        let file = self.base.join("op/policy.json");
        fs::write(&file, v.to_string()).unwrap();
        file.to_str().unwrap().to_owned()
    }

    /// actions-ledger with `args`: exit code, JSON answer, all it printed.
    fn program(&self, args: &[&str]) -> (Option<i32>, Value, String) {
        let mut c = Command::new("python3");
        tree::without_cpt_env(&mut c);
        c.arg(kit_dir().join("bin/actions-ledger.py")).args(args).current_dir(&self.base);
        self.env(&mut c);
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    fn scan(&self, today: &str) -> (Option<i32>, Value, String) {
        let policy = self.policy();
        self.program(&[
            "scan",
            env!("CARGO_BIN_EXE_cpt"),
            "--folder",
            self.folder.to_str().unwrap(),
            "--policy",
            &policy,
            "--ledger",
            self.ledger.to_str().unwrap(),
            "--today",
            today,
        ])
    }

    fn followup(&self, today: &str) -> (Option<i32>, Value, String) {
        let policy = self.policy();
        self.program(&[
            "followup",
            env!("CARGO_BIN_EXE_cpt"),
            "--folder",
            self.folder.to_str().unwrap(),
            "--compartment",
            "example-co",
            "--policy",
            &policy,
            "--ledger",
            self.ledger.to_str().unwrap(),
            "--series",
            "weekly",
            "--today",
            today,
        ])
    }

    fn ledger(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.ledger).unwrap()).unwrap()
    }

    /// The ledger's item whose text is `text` (the latest such).
    fn item(&self, text: &str) -> Value {
        self.ledger()["items"].as_array().unwrap().iter().rev().find(|i| i["text"] == text).cloned().unwrap_or_else(|| panic!("no item {text}"))
    }
}

/// A program's error: exit 2, nothing on stdout, one cpt.error/1 line on stderr, no traceback.
fn error((code, v, all): (Option<i32>, Value, String)) -> String {
    assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
    assert!(all.contains("cpt.error/1") && !all.contains("Traceback"), "{all}");
    all
}

#[test]
fn the_action_tracker_kit_checks_and_asks_for_exactly_one_followup_work() {
    let t = T::new("");
    let (ok, v, all) = t.cpt(&["kit", "check", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    let need = |kind: &str| v["requires"].as_array().unwrap().iter().find(|r| r["type"] == kind).map(|r| r["need"].clone());
    assert_eq!(need("cpt.action-policy/1"), Some(json!("required")));
    let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
    let text = format!("compartment = \"example-co\"\n{}", k.request.label.unwrap());
    let label = cpt::label::Label::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(label.recipe.len(), 1);
    let r = &label.recipe["followup"];
    assert_eq!(r.on, ["followups"]);
    assert_eq!(r.artifact, ["work/followups/{sid}.md"]);
    assert_eq!((r.run.as_deref(), r.review.as_deref()), (Some("followup-writer"), Some("followup-check")));
    assert!(label.intake.contains_key("followups"), "{text}");
    // Installed: the skills for every compartment, the program for the operator; the
    // compartment needs its policy, and the example is one cpt takes.
    let t = T::new("");
    let (ok, _, all) = t.cpt(&["kit", "install", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    assert!(t.root.join("common/knowledge/skills/followup-writer/SKILL.md").is_file());
    assert!(t.root.join("common/knowledge/skills/followup-check/SKILL.md").is_file());
    assert!(t.config.join("kits/action-tracker/bin/actions-ledger.py").is_file());
    let (_, v, all) = t.cpt(&["kit", "status", "action-tracker", "--compartment", "example-co"]);
    assert!(v["requires_satisfied"] == true && v["missing_required"] == json!([]), "{all}");
    let (ok, v, all) = t.cpt(&["kit", "status", "action-tracker", "--compartment", "common"]);
    assert!(!ok && v["missing_required"] == json!(["cpt.action-policy/1"]), "{all}");
}

#[test]
fn scan_takes_the_minutes_items_with_stable_ids_and_a_second_scan_changes_nothing() {
    let t = T::new("");
    let (code, v, all) = t.scan("2026-01-23");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["schema"], "cpt.action-scan/1");
    assert_eq!(v["files"].as_array().unwrap().len(), 2, "{all}");
    // 5 actions and 2 questions of 01-15, and 「予算の確認」 again on 01-22; the 「（完了）」 row
    // of 01-22 reports an earlier action done, it is no new action.
    assert_eq!(v["added"].as_array().unwrap().len(), 8, "{all}");
    let estimate = t.item("環境の準備の見積もり");
    assert_eq!(estimate["id"].as_str().unwrap().len(), 16);
    assert_eq!((estimate["owner"].as_str(), estimate["due"].as_str(), estimate["time"].as_str()), (Some("星野"), Some("2026-01-22"), Some("[10:07]")));
    assert_eq!(estimate["source"], "work/minutes/2026-01-15-weekly.md");
    assert_eq!(estimate["series"], "weekly");
    // Owners through the policy's aliases.
    assert_eq!(t.item("対象チームへの案内文の下書き")["owner"], "山田");
    assert_eq!(t.item("試行の評価項目の案")["owner"], "星野");
    // Closed by the later minutes only: the 宿題 row that says 完了, the decision naming the question.
    assert_eq!(estimate["status"], "closed", "{estimate}");
    assert_eq!(estimate["closed"]["by"], "minutes");
    assert_eq!(estimate["closed"]["source"], "work/minutes/2026-01-22-weekly.md");
    let start = t.item("開始日（2月第1週の案に反対は出なかったが、承認は述べられていない）");
    assert_eq!((start["kind"].as_str(), start["status"].as_str()), (Some("question"), Some("closed")));
    assert_eq!(t.item("評価の担当者")["status"], "open");
    // The budget check written again on 01-22 is carried over, still open.
    let items = t.ledger()["items"].as_array().unwrap().clone();
    let budget: Vec<&Value> = items.iter().filter(|i| i["text"] == "予算の確認").collect();
    assert_eq!(budget.len(), 2);
    assert_eq!(budget[0]["carried_to"], budget[1]["id"]);
    assert!(budget.iter().all(|i| i["status"] == "open"));
    // Again: nothing added, nothing written; the ids are the same.
    let before = fs::read(&t.ledger).unwrap();
    let (code, again, all) = t.scan("2026-01-24");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!((again["added"].clone(), again["changed"].clone()), (json!([]), json!(false)), "{all}");
    assert_eq!(fs::read(&t.ledger).unwrap(), before);
    // The same minutes copied to out/: the same meeting, the same ids, no new item.
    fs::create_dir_all(t.folder.join("out/minutes")).unwrap();
    fs::copy(t.folder.join("work/minutes/2026-01-15-weekly.md"), t.folder.join("out/minutes/2026-01-15-weekly.md")).unwrap();
    let (code, v, all) = t.scan("2026-01-24");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["added"], json!([]), "{all}");
    let copy = v["files"].as_array().unwrap().iter().find(|f| f["path"] == "out/minutes/2026-01-15-weekly.md").unwrap().clone();
    assert_eq!(copy["duplicates"], 7, "{all}");
    // An item gone from its rewritten minutes stays, marked.
    let p = t.folder.join("work/minutes/2026-01-15-weekly.md");
    fs::write(&p, fs::read_to_string(&p).unwrap().replace("- 評価の担当者 [10:33]\n", "")).unwrap();
    fs::remove_file(t.folder.join("out/minutes/2026-01-15-weekly.md")).unwrap();
    let (code, _, all) = t.scan("2026-01-25");
    assert_eq!(code, Some(0), "{all}");
    let gone = t.item("評価の担当者");
    assert_eq!((gone["status"].as_str(), gone["in_source"].as_bool()), (Some("open"), Some(false)), "{gone}");
}

#[test]
fn due_dates_are_read_by_the_policys_forms_and_the_rest_stay_unknown() {
    let t = T::new("");
    let rows = [
        ("2026-12-25", Some("2026-12-25")),
        ("2026/12/24", Some("2026-12-24")),
        ("12/23", Some("2026-12-23")),
        ("12月22日まで", Some("2026-12-22")),
        ("1/5", Some("2027-01-05")),
        ("金曜", Some("2026-12-11")),
        ("来週金曜", Some("2026-12-18")),
        ("来週", Some("2026-12-17")),
        ("なるべく早く", None),
        ("未定", None),
        ("13/45", None),
    ];
    let mut text = String::from(
        "# 運営会議 議事録（2026-12-10）\n\n- 日時：2026-12-10 15:00〜16:00\n\n## 宿題\n\n| 内容 | 担当 | 期限 | 根拠の時刻 |\n|---|---|---|---|\n",
    );
    for (n, (due, _)) in rows.iter().enumerate() {
        text.push_str(&format!("| 項目{n} | 山田さん | {due} | [15:{n:02}] |\n"));
    }
    fs::write(t.folder.join("work/minutes/2026-12-10-steering.md"), &text).unwrap();
    // Minutes with no date: a weekday cannot be counted from anything.
    fs::write(
        t.folder.join("work/minutes/undated.md"),
        "# 運営会議 議事録\n\n## 宿題\n\n| 内容 | 担当 | 期限 | 根拠の時刻 |\n|---|---|---|---|\n| 日付なしの項目 | 星野さん | 金曜 | [09:00] |\n",
    )
    .unwrap();
    let (code, _, all) = t.scan("2026-12-11");
    assert_eq!(code, Some(0), "{all}");
    for (n, (written, want)) in rows.iter().enumerate() {
        let item = t.item(&format!("項目{n}"));
        assert_eq!(item["due"].as_str(), *want, "{written}: {item}");
        assert_eq!(item["due_written"].as_str(), Some(*written));
        assert_eq!(item["series"], "steering");
    }
    assert_eq!(t.item("日付なしの項目")["due"], Value::Null);
}

#[test]
fn followup_puts_one_bundle_grouped_and_a_second_run_puts_nothing_more() {
    let t = T::new(FOLLOWUPS);
    assert_eq!(t.scan("2026-01-27").0, Some(0));
    let (code, v, all) = t.followup("2026-01-27");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(
        (v["schema"].as_str(), v["status"].as_str(), v["name"].as_str()),
        (Some("cpt.action-followup/1"), Some("put"), Some("weekly-20260127.md")),
        "{all}"
    );
    assert_eq!(v["counts"], json!({"overdue": 3, "due_soon": 1, "open": 0, "unknown_due": 0, "questions": 1, "closed": 2}), "{all}");
    let put = t.folder.join("inbox/followups/weekly-20260127.md");
    let md = fs::read_to_string(&put).unwrap();
    assert_eq!(v["sha256"], cpt::audit::sha256_hex(md.as_bytes()));
    let at = |s: &str| md.find(s).unwrap_or_else(|| panic!("{s} not in\n{md}"));
    // Each item under its group, with the source and the cited time.
    assert!(at("## 期限切れ") < at("対象チームへの案内文の下書き") && at("対象チームへの案内文の下書き") < at("## 期限間近"), "{md}");
    assert!(at("## 期限間近") < at("予算の確認") && at("予算の確認") < at("## 未完了"), "{md}");
    assert!(at("## 未決事項") < at("評価の担当者") && at("評価の担当者") < at("## 前回の追跡から完了したもの"), "{md}");
    assert!(at("## 前回の追跡から完了したもの") < at("環境の準備の見積もり"), "{md}");
    assert!(md.contains("work/minutes/2026-01-15-weekly.md | [10:14]"), "{md}");
    assert!(md.contains("前回から持ち越し"), "{md}");
    // The carried-over budget check is listed once, as its later item.
    assert_eq!(md.matches("予算の確認").count(), 1, "{md}");
    // The put is cpt's, audited; the ledger records it.
    let log = serde_json::to_string(&cpt::audit::read(&t.root, None, None).unwrap()).unwrap();
    assert!(log.contains("\"event\":\"put\"") && log.contains("weekly-20260127.md"), "{log}");
    assert_eq!(t.ledger()["followups"].as_array().unwrap().len(), 1);
    // The same day again: recorded already, nothing put.
    let (code, v, all) = t.followup("2026-01-27");
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("already-recorded")), "{all}");
    assert_eq!(fs::read_dir(t.folder.join("inbox/followups")).unwrap().count(), 1);
    // The next day: the closed items were reported already.
    let (code, v, all) = t.followup("2026-01-28");
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("put")), "{all}");
    assert_eq!(v["counts"]["closed"], 0, "{all}");
    let md = fs::read_to_string(t.folder.join("inbox/followups/weekly-20260128.md")).unwrap();
    assert!(md.contains("前回の追跡：weekly-20260127.md"), "{md}");
    // Recovery only counts a byte-identical delivery.
    let before = fs::read(&t.ledger).unwrap();
    let path = t.folder.join("inbox/followups/weekly-20260129.md");
    fs::write(&path, "earlier\n").unwrap();
    let (code, v, all) = t.followup("2026-01-29");
    assert_eq!((code, v["status"].as_str()), (Some(1), Some("refused")), "{all}");
    assert_eq!(fs::read(&t.ledger).unwrap(), before);
    fs::remove_file(path).unwrap();
    assert_eq!(t.followup("2026-01-29").0, Some(0));
    fs::write(&t.ledger, before).unwrap();
    let (code, v, all) = t.followup("2026-01-29");
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("already-there")), "{all}");
    assert_eq!(t.ledger()["followups"].as_array().unwrap().len(), 3);
}

#[test]
fn a_followup_cpt_refuses_is_not_recorded() {
    // No [intake.followups] in the label: cpt refuses the put.
    let t = T::new("");
    assert_eq!(t.scan("2026-01-27").0, Some(0));
    let (code, v, all) = t.followup("2026-01-27");
    assert_eq!((code, v["status"].as_str()), (Some(1), Some("refused")), "{all}");
    assert!(v["reason"].as_str().unwrap().contains("followups"), "{all}");
    assert_eq!(t.ledger()["followups"], json!([]));
    assert!(!t.folder.join("inbox/followups").exists());
    // An unknown series is bad input.
    let policy = t.policy();
    let (f, l) = (t.folder.to_str().unwrap().to_owned(), t.ledger.to_str().unwrap().to_owned());
    let bad =
        ["followup", env!("CARGO_BIN_EXE_cpt"), "--folder", &f, "--compartment", "example-co", "--policy", &policy, "--ledger", &l, "--series", "monthly"];
    assert!(error(t.program(&bad)).contains("monthly"));
}

#[test]
fn a_person_closes_an_item_in_the_ledger_with_the_reason() {
    let t = T::new(FOLLOWUPS);
    assert_eq!(t.scan("2026-01-27").0, Some(0));
    let id = t.item("評価の担当者")["id"].as_str().unwrap().to_owned();
    let ledger = t.ledger.to_str().unwrap().to_owned();
    let short = format!("#{}", &id[..8]);
    let (code, v, all) = t.program(&["close", &ledger, &short, "--reason", "メールで担当が決まった", "--by", "山田", "--today", "2026-01-27"]);
    assert_eq!((code, v["schema"].as_str(), v["status"].as_str()), (Some(0), Some("cpt.action-close/1"), Some("closed")), "{all}");
    let item = t.item("評価の担当者");
    assert_eq!(
        (item["status"].as_str(), item["closed"]["by"].as_str(), item["closed"]["reason"].as_str()),
        (Some("closed"), Some("person"), Some("メールで担当が決まった"))
    );
    let events = t.ledger()["events"].clone();
    assert_eq!(events[0]["event"], "close");
    assert_eq!(events[0]["id"], id.as_str());
    // Closed already: said so, nothing changed.
    let before = fs::read(&t.ledger).unwrap();
    let (code, v, all) = t.program(&["close", &ledger, &id, "--reason", "again"]);
    assert_eq!((code, v["status"].as_str()), (Some(1), Some("already-closed")), "{all}");
    assert_eq!(fs::read(&t.ledger).unwrap(), before);
    // The person's close shows in the next follow-up's closed items, with the reason.
    let (code, _, all) = t.followup("2026-01-27");
    assert_eq!(code, Some(0), "{all}");
    let md = fs::read_to_string(t.folder.join("inbox/followups/weekly-20260127.md")).unwrap();
    assert!(md.contains("人の印（2026-01-27）：メールで担当が決まった"), "{md}");
    // No such item; a reason on two lines.
    error(t.program(&["close", &ledger, "ffffffffffff", "--reason", "x"]));
    error(t.program(&["close", &ledger, &id, "--reason", "a\nb"]));
}

#[test]
fn minutes_through_a_link_or_outside_the_folder_are_refused() {
    let t = T::new("");
    // A link in work/minutes/ to minutes outside the compartment: not read.
    let outside = t.base.join("elsewhere.md");
    fs::copy(kit_dir().join("examples/minutes/2026-01-15-weekly.md"), &outside).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, t.folder.join("work/minutes/linked.md")).unwrap();
    // A link to a file inside the folder is not read either: minutes are plain files.
    fs::create_dir_all(t.folder.join("notes")).unwrap();
    fs::copy(kit_dir().join("examples/minutes/2026-01-15-weekly.md"), t.folder.join("notes/real.md")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(t.folder.join("notes/real.md"), t.folder.join("work/minutes/inner.md")).unwrap();
    // A linked folder, too.
    fs::create_dir_all(t.base.join("other/minutes")).unwrap();
    fs::copy(kit_dir().join("examples/minutes/2026-01-22-weekly.md"), t.base.join("other/minutes/x.md")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(t.base.join("other"), t.folder.join("out")).unwrap();
    fs::remove_file(t.folder.join("work/minutes/2026-01-15-weekly.md")).unwrap();
    fs::remove_file(t.folder.join("work/minutes/2026-01-22-weekly.md")).unwrap();
    let (code, v, all) = t.scan("2026-01-27");
    #[cfg(unix)]
    {
        assert_eq!(code, Some(1), "{all}");
        let refused: Vec<&str> = v["refused"].as_array().unwrap().iter().map(|r| r["path"].as_str().unwrap()).collect();
        assert_eq!(refused, ["work/minutes/inner.md", "work/minutes/linked.md", "out/minutes/x.md"], "{all}");
        assert!(v["refused"][0]["why"].as_str().unwrap().contains("link"), "{all}");
        assert_eq!((v["files"].clone(), v["added"].clone()), (json!([]), json!([])), "{all}");
    }
    let _ = (code, v);
    // A policy whose glob leaves the folder is bad input.
    let c = cpt::CompartmentId::new("example-co").unwrap();
    let policy = fs::read_to_string(kit_dir().join("examples/action-policy.toml"))
        .unwrap()
        .replace("name = \"default\"", "name = \"escape\"")
        .replace("minutes = [\"work/minutes/*.md\", \"out/minutes/*.md\"]", "minutes = [\"../*.md\"]");
    cpt::defs::put(&t.root, &c, &policy, cpt::defs::Put::Add, "person:me").unwrap();
    let (ok, shown, all) = t.cpt(&["def", "show", "example-co", "cpt.action-policy/1", "escape"]);
    assert!(ok, "{all}");
    let file = t.base.join("op/escape.json");
    fs::write(&file, shown.to_string()).unwrap();
    let (f, l) = (t.folder.to_str().unwrap().to_owned(), t.ledger.to_str().unwrap().to_owned());
    assert!(error(t.program(&["scan", env!("CARGO_BIN_EXE_cpt"), "--folder", &f, "--policy", file.to_str().unwrap(), "--ledger", &l])).contains("inside it"));
    // A ledger in the compartment folder, where a session could write it: refused.
    let policy = t.policy();
    let inner = t.folder.join("ledger.json");
    let all = error(t.program(&["scan", env!("CARGO_BIN_EXE_cpt"), "--folder", &f, "--policy", &policy, "--ledger", inner.to_str().unwrap()]));
    assert!(all.contains("outside"), "{all}");
    // The policy as its TOML file, not as cpt def show printed it: refused.
    let toml = kit_dir().join("examples/action-policy.toml");
    error(t.program(&["scan", env!("CARGO_BIN_EXE_cpt"), "--folder", &f, "--policy", toml.to_str().unwrap(), "--ledger", &l]));
}
