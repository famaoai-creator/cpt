//! The periodic-digest kit (kits/periodic-digest): it checks as a cpt.kit/2 kit, asks for one
//! digest Work, needs the compartment's digest plan; digest-collect puts one bundle per period
//! with only new items (through cpt intake put, with the real cpt), skips and caps as the plan
//! says and refuses links; digest-lint passes a cited digest and flags an uncited or unknown line.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[path = "support/tree.rs"]
mod tree;

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/periodic-digest")
}

/// The plan the collection tests use: UTC days, the example's skips, small caps.
const PLAN: &str = r#"schema = "cpt.digest-plan/1"
name = "ops"
title = "運用ダイジェスト"
sources = ["alerts", "news"]
period = "daily"
timezone = "UTC"
max_items = 3
item_bytes = 256
skip = ["*.tmp", "news/*-ad.md"]
action_rule = "期限か作業を明示的に求めている項目"
"#;

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
    folder: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        let folder = root.join("b");
        for d in [root.join("common"), folder.clone(), config.clone(), state.clone(), base.join("operator")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
        let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
        let label = format!("compartment = \"example-co\"\n[intake.alerts]\nkind = \"drop\"\n\n[intake.news]\nkind = \"drop\"\n{}", k.request.label.unwrap());
        fs::write(folder.join(".label.toml"), label).unwrap();
        T { _t: t, base, root, config, state, folder }
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let o = tree::cpt()
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .env("HOME", &self.base)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// The plan added to example-co and shown by cpt (`cpt def show`), as a file.
    fn plan(&self, text: &str) -> String {
        let c = cpt::CompartmentId::new("example-co").unwrap();
        cpt::defs::put(&self.root, &c, text, cpt::defs::Put::Add, "person:me").unwrap();
        let name = text.lines().find_map(|l| l.strip_prefix("name = \"")).unwrap().trim_end_matches('"').to_owned();
        let (ok, v, all) = self.cpt(&["def", "show", "example-co", "cpt.digest-plan/1", &name]);
        assert!(ok, "{all}");
        let file = self.base.join(format!("{name}.json"));
        fs::write(&file, v.to_string()).unwrap();
        file.to_str().unwrap().to_owned()
    }

    /// An item arrived in inbox/<source>/<name> at unix time `at`.
    fn arrive(&self, source: &str, name: &str, text: &str, at: u64) {
        let dir = self.folder.join("inbox").join(source);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, text).unwrap();
        fs::File::options().write(true).open(&p).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
    }

    fn state_file(&self) -> String {
        self.base.join("operator/digest-state.json").to_str().unwrap().to_owned()
    }

    /// One digest-collect run at unix time `now`: exit code, answer, all it printed.
    fn collect(&self, plan: &str, now: u64) -> (Option<i32>, Value, String) {
        let at = cpt::clock::rfc3339(now as i64);
        let folder = self.folder.to_str().unwrap().to_owned();
        let state = self.state_file();
        let args = [env!("CARGO_BIN_EXE_cpt"), "--folder", &folder, "--compartment", "example-co", "--plan", plan, "--state", &state, "--now", &at];
        let mut c = Command::new("python3");
        tree::without_cpt_env(&mut c);
        let o = c
            .arg(kit_dir().join("bin/digest-collect.py"))
            .arg("collect")
            .args(args)
            .current_dir(&self.base)
            .stdin(Stdio::null())
            .env("HOME", &self.base)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    fn bundle(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join("inbox/digests").join(name)).unwrap()
    }
}

/// A time well inside a UTC day, a minute ahead of now (files made now are not in the future).
fn now() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 60;
    if t % 86_400 > 86_400 - 3_600 {
        t + 7_200
    } else {
        t
    }
}

fn day(unix: u64) -> String {
    cpt::clock::date(unix as i64).replace('-', "")
}

fn names(v: &Value) -> Vec<String> {
    v["items"].as_array().unwrap().iter().map(|i| format!("{}/{}", i["source"].as_str().unwrap(), i["name"].as_str().unwrap())).collect()
}

/// Run digest-lint: exit code, the rules it found, all it printed.
fn lint(digest: &str, plan: &str, bundle: &str) -> (Option<i32>, Vec<String>, String) {
    let o = Command::new("python3")
        .arg(kit_dir().join("bin/digest-lint.py"))
        .args([digest, "--plan", plan, "--bundle", bundle])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
    let rules = v["findings"].as_array().map(|f| f.iter().map(|x| x["rule"].as_str().unwrap().to_owned()).collect()).unwrap_or_default();
    (o.status.code(), rules, format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn the_periodic_digest_kit_checks_and_asks_for_exactly_one_digest_work() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "check", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    let need = v["requires"].as_array().unwrap().iter().find(|r| r["type"] == "cpt.digest-plan/1").map(|r| r["need"].clone());
    assert_eq!(need, Some(json!("required")), "{all}");
    let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
    let text = format!("compartment = \"example-co\"\n{}", k.request.label.unwrap());
    let label = cpt::label::Label::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(label.recipe.len(), 1);
    let digest = &label.recipe["digest"];
    assert_eq!(digest.on, ["digests"]);
    assert_eq!(digest.artifact, ["work/digests/{sid}.md"]);
    assert_eq!((digest.run.as_deref(), digest.review.as_deref()), (Some("digest-writer"), Some("digest-check")));
    assert!(label.intake.contains_key("digests"), "{text}");
}

#[test]
fn installing_the_kit_needs_the_digest_plan_and_takes_the_example() {
    let t = T::new();
    let (ok, _, all) = t.cpt(&["kit", "install", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    assert!(t.root.join("common/knowledge/skills/digest-writer/SKILL.md").is_file());
    for p in ["digest-collect.py", "digest-lint.py", "digestlib.py", "cpt_client.py"] {
        assert!(t.config.join("kits/periodic-digest/bin").join(p).is_file(), "{p}");
    }
    let (ok, v, all) = t.cpt(&["kit", "status", "periodic-digest", "--compartment", "example-co"]);
    assert!(!ok && v["missing_required"] == json!(["cpt.digest-plan/1"]), "{all}");
    let example = fs::read_to_string(kit_dir().join("examples/digest-plan.toml")).unwrap();
    t.plan(&example);
    let (_, v, all) = t.cpt(&["kit", "status", "periodic-digest", "--compartment", "example-co"]);
    assert!(v["requires_satisfied"] == true && v["missing_required"] == json!([]), "{all}");
}

#[test]
fn collect_puts_one_bundle_of_new_items_and_a_second_run_puts_nothing() {
    let t = T::new();
    let plan = t.plan(PLAN);
    let now = now();
    t.arrive("alerts", "a1.md", "障害：決済 API が 5xx を返している。17時までに切り戻し判断が必要。", now - 7_200);
    t.arrive("news", "n1.md", "業界ニュース：新しいガイドラインの案が公開された。", now - 3_600);
    t.arrive("news", "old.md", "先週の記事", now - 3 * 86_400);
    t.arrive("alerts", "scratch.tmp", "書きかけ", now - 600);
    t.arrive("news", "promo-ad.md", "広告", now - 600);
    t.arrive("alerts", ".partial.md", "書きかけ", now - 600);
    t.arrive("news", "long.md", &"長い本文。".repeat(200), now - 1_800);
    let (code, v, all) = t.collect(&plan, now);
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("put")), "{all}");
    // Oldest first; the day before the first run only; skips and dot-names left out.
    assert_eq!(names(&v), ["alerts/a1.md", "news/n1.md", "news/long.md"], "{all}");
    let skipped: Vec<_> = v["skipped"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(skipped, ["scratch.tmp", "promo-ad.md"], "{all}");
    let name = format!("ops-{}.md", day(now));
    assert_eq!(v["name"], json!(name));
    let bundle = t.bundle(&name);
    assert!(bundle.contains("## [item: alerts/a1.md]") && bundle.contains("- action_rule: 期限か作業を明示的に求めている項目"), "{bundle}");
    // An item's text is cut at item_bytes and says so.
    let long = v["items"].as_array().unwrap().iter().find(|i| i["name"] == "long.md").unwrap();
    assert_eq!(long["truncated"], json!(true), "{all}");
    assert!(bundle.len() < 3_000, "{bundle}");
    let state: Value = serde_json::from_str(&fs::read_to_string(t.state_file()).unwrap()).unwrap();
    assert_eq!(state["schema"], "cpt.digest-state/1");
    assert_eq!(state["plans"]["example-co/ops"]["last_name"], json!(name));

    // Again, at the same time: nothing new, nothing put.
    let (code, v, all) = t.collect(&plan, now);
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("nothing-new")), "{all}");
    // An item arriving later the same day waits: this period's bundle is put.
    t.arrive("alerts", "a2.md", "障害は復旧した。", now + 10);
    let (code, v, all) = t.collect(&plan, now + 20);
    assert_eq!((code, v["status"].as_str(), v["waiting"].as_u64()), (Some(0), Some("already-put"), Some(1)), "{all}");
    // The next day's bundle holds only it, and names the previous bundle.
    let (code, v, all) = t.collect(&plan, now + 86_400);
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("put")), "{all}");
    assert_eq!(names(&v), ["alerts/a2.md"], "{all}");
    let next = t.bundle(&format!("ops-{}.md", day(now + 86_400)));
    assert!(next.contains(&format!("- previous: {name}")) && !next.contains("a1.md"), "{next}");
}

#[test]
fn collect_caps_a_bundle_and_recovers_a_put_whose_cut_was_not_recorded() {
    let t = T::new();
    let plan = t.plan(&PLAN.replace("max_items = 3", "max_items = 1"));
    let now = now();
    t.arrive("alerts", "a1.md", "一件目", now - 7_200);
    t.arrive("alerts", "a2.md", "二件目", now - 3_600);
    let (code, v, all) = t.collect(&plan, now);
    assert_eq!((code, v["status"].as_str(), v["more"].as_bool(), v["waiting"].as_u64()), (Some(0), Some("put"), Some(true), Some(1)), "{all}");
    assert_eq!(names(&v), ["alerts/a1.md"], "{all}");
    // The state is lost: the bundle already there is read back, and its cut recorded.
    fs::remove_file(t.state_file()).unwrap();
    let path = t.folder.join("inbox/digests").join(v["name"].as_str().unwrap());
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.replace("- plan: ops", "- plan: other")).unwrap();
    let (_, refused, all) = t.collect(&plan, now + 10);
    assert_eq!(refused["status"], "refused", "{all}");
    assert!(!Path::new(&t.state_file()).exists());
    fs::write(&path, original).unwrap();
    let (code, v, all) = t.collect(&plan, now + 10);
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("already-put")), "{all}");
    // What the cap left out comes in the next period, and only it.
    let (code, v, all) = t.collect(&plan, now + 86_400);
    assert_eq!((code, v["status"].as_str()), (Some(0), Some("put")), "{all}");
    assert_eq!(names(&v), ["alerts/a2.md"], "{all}");
}

#[cfg(unix)]
#[test]
fn collect_refuses_a_link_and_a_linked_source_folder() {
    let t = T::new();
    let plan = t.plan(PLAN);
    let now = now();
    let secret = t.base.join("operator/secret.md");
    fs::write(&secret, "外のファイル").unwrap();
    t.arrive("alerts", "a1.md", "通知", now - 600);
    std::os::unix::fs::symlink(&secret, t.folder.join("inbox/alerts/link.md")).unwrap();
    let (code, v, all) = t.collect(&plan, now);
    // The plain item is put; the link is refused, never read, and the run says so (exit 1).
    assert_eq!((code, v["status"].as_str()), (Some(1), Some("put")), "{all}");
    assert_eq!(names(&v), ["alerts/a1.md"], "{all}");
    assert_eq!(v["refused"][0]["name"], json!("link.md"), "{all}");
    assert!(!t.bundle(v["name"].as_str().unwrap()).contains("外のファイル"));
    // A source folder that is a link: nothing is put, and no cut is recorded.
    let outside = t.base.join("operator/news");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("n1.md"), "外").unwrap();
    std::os::unix::fs::symlink(&outside, t.folder.join("inbox/news")).unwrap();
    let before = fs::read_to_string(t.state_file()).unwrap();
    let (code, v, all) = t.collect(&plan, now + 86_400);
    assert_eq!((code, v["status"].as_str()), (Some(1), Some("refused")), "{all}");
    assert_eq!(fs::read_to_string(t.state_file()).unwrap(), before);
}

#[test]
fn collect_reports_bad_input_as_an_error() {
    let t = T::new();
    // A plan as its TOML file, not cpt def show's answer.
    let toml = kit_dir().join("examples/digest-plan.toml");
    let (code, v, all) = t.collect(toml.to_str().unwrap(), now());
    assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
    assert!(all.contains("cpt.error/1") && !all.contains("Traceback"), "{all}");
    // A plan reading its own bundles.
    let plan = t.plan(&PLAN.replace("[\"alerts\", \"news\"]", "[\"alerts\", \"digests\"]"));
    let (code, _, all) = t.collect(&plan, now());
    assert!(code == Some(2) && all.contains("digests"), "{all}");
}

#[test]
fn digest_lint_passes_a_cited_digest_and_flags_an_uncited_or_unknown_line() {
    let t = T::new();
    let plan = t.plan(PLAN);
    let now = now();
    t.arrive("alerts", "a1.md", "障害：17時までに切り戻し判断が必要。", now - 7_200);
    t.arrive("news", "n1.md", "ガイドライン案の公開", now - 3_600);
    let (code, v, all) = t.collect(&plan, now);
    assert_eq!(code, Some(0), "{all}");
    let bundle = t.folder.join("inbox/digests").join(v["name"].as_str().unwrap());
    let bundle = bundle.to_str().unwrap();
    let good = "# 運用ダイジェスト\n\n## 前回からの変化\n\n- 決済 API の障害が新たに発生 [item: alerts/a1.md]\n\n## 要対応\n\n- 17時までに切り戻しを判断する [item: alerts/a1.md]\n\n## 参考\n\n- ガイドライン案が公開された [item: news/n1.md]\n";
    let digest = t.base.join("digest.md");
    fs::write(&digest, good).unwrap();
    let (code, rules, all) = lint(digest.to_str().unwrap(), &plan, bundle);
    assert_eq!((code, rules), (Some(0), vec![]), "{all}");
    let bad = good
        .replace("- ガイドライン案が公開された [item: news/n1.md]", "- ガイドライン案が公開された")
        .replace("[item: alerts/a1.md]\n\n## 参考", "[item: alerts/zz.md]\n\n## 参考");
    fs::write(&digest, bad).unwrap();
    let (code, rules, all) = lint(digest.to_str().unwrap(), &plan, bundle);
    assert_eq!((code, rules), (Some(1), vec!["unknown-item".to_owned(), "uncited".to_owned()]), "{all}");
    // Sections out of the plan's order, or missing.
    fs::write(&digest, "## 要対応\n\n- なし\n\n## 前回からの変化\n\n- なし\n").unwrap();
    let (code, rules, all) = lint(digest.to_str().unwrap(), &plan, bundle);
    assert_eq!((code, rules), (Some(1), vec!["section-missing".to_owned(), "section-order".to_owned()]), "{all}");
}
