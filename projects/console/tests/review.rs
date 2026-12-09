//! Reviewing a Work's artifact from the GUI: one new, numbered round per save in the
//! compartment's `reviews` drop folder (which intake takes in without opening a Work), only
//! for the person, only for the artifact as the console read it; the history and the rework
//! note; the rendered page served once, sandboxed.
//!
//! The operator's files the settings edit (`cpt config get|put`) are here too: they need
//! the real cpt and the same environment.
//!
//! These run the real cpt (`cpt work show`, `cpt intake status`): build it first
//! (`cargo build -p cpt`, which `cargo test --workspace` does). They share the process's
//! environment (HOME, cpt's folders): each holds `serial()` while it runs.

use cpt_console::config::{self, Config};
use cpt_console::extension::Extensions;
use cpt_console::server::{handle, Request, FRAME_CSP};
use cpt_console::source::Source;
use cpt_console::Console;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

const KEY: &str = "00112233445566778899aabbccddeeff";
const PORT: u16 = 4568;
const MINUTES: &str = "# 週次定例 議事録\n\n- 出席者：山田さん、星野さん\n\n## 決定事項\n\n- 資料を来週出す [10:02]\n|---|---|\n\n## 宿題\n\n- 星野さんが見積もりを送る [10:15]\n";

fn cpt_exe() -> PathBuf {
    let me = std::env::current_exe().unwrap();
    let mut places: Vec<PathBuf> = me.ancestors().skip(1).map(|d| d.join("cpt")).collect();
    places.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/cpt"));
    places
        .into_iter()
        .find(|p| p.is_file())
        .expect("cpt is not built: run cargo build -p cpt (or cargo test --workspace) first")
}

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    work: String,
}

impl T {
    /// A tree with example-co (its label has the `reviews` drop source unless `reviews` is
    /// false) and a Work whose artifact is the minutes.
    fn new(reviews: bool) -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let root = base.join("tree");
        for d in [
            root.join("common"),
            root.join("b/work/minutes"),
            base.join("config"),
            base.join("state"),
        ] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt_client::layout::ROOT_FILE), "").unwrap();
        fs::write(
            root.join("common").join(cpt_client::layout::LABEL_FILE),
            "compartment = \"common\"\n",
        )
        .unwrap();
        let label = if reviews {
            "compartment = \"example-co\"\n\n[intake.reviews]\nkind = \"drop\"\n"
        } else {
            "compartment = \"example-co\"\n"
        };
        fs::write(root.join("b").join(cpt_client::layout::LABEL_FILE), label).unwrap();
        fs::write(root.join("b/work/minutes/m1.md"), MINUTES).unwrap();
        fs::write(root.join("b/work/minutes/m1.html"), "<!DOCTYPE html><html><head><style>h1{color:red}</style></head><body><h1>週次定例</h1><script>alert(1)</script></body></html>").unwrap();
        // HOME and cpt's folders are the test's: the console's cpt sees them too.
        std::env::set_var("HOME", &base);
        std::env::set_var(cpt_client::env::CONFIG_DIR, base.join("config"));
        std::env::set_var(cpt_client::env::STATE_DIR, base.join("state"));
        std::env::remove_var(cpt_client::env::SESSION);
        let mut me = T {
            _t: t,
            base,
            root,
            work: String::new(),
        };
        me.work = me.open("work/minutes/m1.md");
        me
    }

    /// Open a Work in example-co whose artifact is `artifact`: its id.
    fn open(&self, artifact: &str) -> String {
        let (ok, out) = self.cpt(
            Some("b"),
            &["work", "open", "--goal", "minutes", "--artifact", artifact],
        );
        assert!(ok, "{out}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        v["work"].as_str().unwrap().to_owned()
    }

    /// The name of round `n` of Work `work`'s `m1.md`.
    fn round_file(work: &str, n: u32) -> String {
        format!("m1--{work}--review-{n:03}.json")
    }

    fn cpt(&self, dir: Option<&str>, args: &[&str]) -> (bool, String) {
        let o = cpt_client::Cpt::new(cpt_exe())
            .in_dir(dir.map_or(self.root.clone(), |d| self.root.join(d)))
            .command(args)
            .output()
            .unwrap();
        (
            o.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }

    fn console(&self, person: bool) -> RwLock<Console> {
        let path = self.base.join("console.toml");
        fs::write(&path, config::DEFAULT).unwrap();
        RwLock::new(Console {
            config: Config::load(&path).unwrap(),
            path,
            source: Source {
                exe: cpt_exe(),
                root: self.root.clone(),
                compartments: vec![("example-co".into(), self.root.join("b"))],
                person: person.then(|| "g1.secret".into()),
            },
            ext: Extensions::default(),
        })
    }

    fn rounds(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root.join("b/inbox/reviews"))
            .map(|r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

fn req(method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Request {
    let (path, q) = path.split_once('?').unwrap_or((path, ""));
    Request {
        method: method.into(),
        path: path.into(),
        query: q
            .split('&')
            .filter(|x| !x.is_empty())
            .map(|kv| {
                kv.split_once('=')
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .unwrap()
            })
            .collect(),
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
    }
}

fn call(c: &RwLock<Console>, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let host = format!("127.0.0.1:{PORT}");
    let r = handle(
        c,
        KEY,
        PORT,
        &req(
            method,
            path,
            &[("Host", &host), ("X-Cpt-Console", KEY)],
            body,
        ),
    );
    (
        r.status,
        serde_json::from_slice(&r.body).unwrap_or(Value::Null),
    )
}

fn view(c: &RwLock<Console>, t: &T) -> Value {
    view_of(c, &t.work)
}

fn view_of(c: &RwLock<Console>, work: &str) -> Value {
    let (st, v) = call(
        c,
        "GET",
        &format!("/api/review?compartment=example-co&work={work}"),
        None,
    );
    assert_eq!(st, 200, "{v}");
    v
}

/// Save a round of one comment on Work `work`'s first heading: the answer.
fn comment(c: &RwLock<Console>, work: &str) -> Value {
    let v = view_of(c, work);
    let (st, r) = call(
        c,
        "POST",
        "/api/review",
        Some(&json!({
            "compartment": "example-co", "work": work, "artifact_sha256": v["artifact_sha256"],
            "comments": [{ "line": line_of(&v, "議事録"), "quote": "", "note": "日付を入れる" }],
        })),
    );
    assert_eq!(st, 200, "{r}");
    r
}

fn rounds_of(v: &Value) -> Vec<(u64, String)> {
    v["history"]["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["round"].as_u64().unwrap(), r["file"].as_str().unwrap().to_owned()))
        .collect()
}

fn line_of(v: &Value, text: &str) -> u64 {
    v["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["text"].as_str().unwrap().contains(text))
        .unwrap()["line"]
        .as_u64()
        .unwrap()
}

// All in one test: the tests share the process's environment (HOME, cpt's folders).
#[test]
fn a_review_round_is_new_numbered_the_person_s_and_reworks_the_one_work() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    // Intake has seen the folder once: what is dropped later lands.
    assert!(t.cpt(None, &["intake", "poll", "--now"]).0);

    let v = view(&c, &t);
    assert_eq!(v["schema"], "cpt.artifact-review-view/1");
    assert_eq!(v["artifact"], "work/minutes/m1.md");
    assert!(
        v["rendered"]["sha256"].is_string(),
        "the rendered page beside it: {v}"
    );
    assert_eq!(v["history"]["rounds"].as_array().unwrap().len(), 0);
    let decided = line_of(&v, "資料を来週出す");
    let homework = line_of(&v, "見積もり");
    let sha = v["artifact_sha256"].as_str().unwrap().to_owned();
    let round = json!({
        "compartment": "example-co", "work": t.work, "artifact_sha256": sha,
        "comments": [{ "line": homework, "quote": "見積もり", "note": "金額の上限も書く" }],
        "edits": [{ "line": decided, "text": "資料を12月15日までに出す [10:02]" }],
    });
    let (st, r1) = call(&c, "POST", "/api/review", Some(&round));
    assert_eq!(st, 200, "{r1}");
    let first = T::round_file(&t.work, 1);
    assert_eq!(
        (r1["round"].as_u64(), r1["file"].as_str()),
        (Some(1), Some(format!("inbox/reviews/{first}").as_str()))
    );
    let rec: Value = serde_json::from_str(
        &fs::read_to_string(t.root.join("b/inbox/reviews").join(&first)).unwrap(),
    )
    .unwrap();
    assert_eq!(rec["schema"], "cpt.artifact-review/1");
    assert_eq!(rec["reviewer"], "person");
    assert_eq!(rec["artifact_sha256"], sha);
    assert_eq!(
        rec["edits"][0]["before"], "- 資料を来週出す [10:02]",
        "the line as the console read it"
    );
    assert_eq!(
        rec["edits"][0]["after"],
        "- 資料を12月15日までに出す [10:02]"
    );
    assert_eq!(
        rec["comments"][0]["context"],
        "星野さんが見積もりを送る [10:15]"
    );
    // A second save is the second round: the first is never overwritten.
    let (st, r2) = call(
        &c,
        "POST",
        "/api/review",
        Some(
            &json!({ "compartment": "example-co", "work": t.work, "artifact_sha256": sha, "comments": [{ "line": decided, "quote": "", "note": "誰が出すか" }] }),
        ),
    );
    assert_eq!(st, 200, "{r2}");
    assert_eq!(r2["round"], 2);
    assert_eq!(t.rounds(), [first.clone(), T::round_file(&t.work, 2)]);
    assert_eq!(
        serde_json::from_str::<Value>(
            &fs::read_to_string(t.root.join("b/inbox/reviews").join(&first)).unwrap()
        )
        .unwrap(),
        rec
    );

    // History and the rework note of the latest round; answered once the log says so.
    let (st, h) = call(
        &c,
        "GET",
        &format!("/api/review/history?compartment=example-co&work={}", t.work),
        None,
    );
    assert_eq!(st, 200, "{h}");
    assert_eq!(h["schema"], "cpt.artifact-review-history/1");
    let rs = h["rounds"].as_array().unwrap();
    assert_eq!(
        (
            rs[0]["comments"].as_u64(),
            rs[0]["edits"].as_u64(),
            rs[0]["answered"].as_bool()
        ),
        (Some(1), Some(1), Some(false))
    );
    fs::write(
        t.root.join("b/work/minutes/m1.review-log.md"),
        "# m1 のレビュー対応\n\n## Round 1\n\n- 見積もり：上限を書いた\n",
    )
    .unwrap();
    let v = view(&c, &t);
    let rs = v["history"]["rounds"].as_array().unwrap();
    assert_eq!(
        (rs[0]["answered"].as_bool(), rs[1]["answered"].as_bool()),
        (Some(true), Some(false))
    );
    let note = v["rework_note"].as_str().unwrap();
    assert!(
        note.contains(&format!("inbox/reviews/{}", T::round_file(&t.work, 2)))
            && note.contains("コメント1件")
            && note.contains("## Round 2"),
        "{note}"
    );
    // The verdict stays the person's command, its note filled from the round.
    let review = v["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "person")
        .expect("the review form");
    assert_eq!(review["argv"], json!(["work", "review", t.work]));
    assert_eq!(review["fields"][1]["value"], note);

    // Intake takes the rounds in, and opens no Work for them: the one Work is reworked.
    let (ok, out) = t.cpt(None, &["intake", "poll", "--now"]);
    assert!(ok && out.contains("\"landed\": 2"), "{out}");
    let (_, list) = t.cpt(None, &["work", "list"]);
    assert_eq!(
        serde_json::from_str::<Value>(&list).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{list}"
    );

    // Refused: a console that acts for no one; an artifact changed since it was read; a
    // quote not in its line; a line that is not a block; nothing to save.
    let nobody = t.console(false);
    let (st, e) = call(&nobody, "POST", "/api/review", Some(&round));
    assert!(
        st == 409 && e["error"].as_str().unwrap().contains("acts for no one"),
        "{e}"
    );
    assert!(!view(&nobody, &t)["can_save"].as_bool().unwrap());
    let bad = |patch: Value| {
        let mut b = round.clone();
        for (k, v) in patch.as_object().unwrap() {
            b[k] = v.clone();
        }
        call(&c, "POST", "/api/review", Some(&b))
    };
    assert_eq!(bad(json!({ "artifact_sha256": "0".repeat(64) })).0, 409);
    assert_eq!(bad(json!({ "comments": [{ "line": homework, "quote": "ない言葉", "note": "x" }], "edits": [] })).0, 409);
    assert_eq!(
        bad(json!({ "comments": [], "edits": [{ "line": decided + 1, "text": "x" }] })).0,
        409,
        "a table separator is not edited"
    );
    assert_eq!(bad(json!({ "comments": [], "edits": [] })).0, 409);
    assert_eq!(bad(json!({ "comments": [{ "line": homework, "quote": "", "note": "a\u{0007}b" }], "edits": [] })).0, 409);
    assert_eq!(t.rounds().len(), 2, "nothing refused was written");

    // The API answers only with the key, only this host and page.
    let host = format!("127.0.0.1:{PORT}");
    for headers in [
        vec![("Host", host.as_str())],
        vec![("Host", host.as_str()), ("X-Cpt-Console", "ff")],
        vec![
            ("Host", host.as_str()),
            ("X-Cpt-Console", KEY),
            ("Origin", "http://evil.example"),
        ],
        vec![("Host", "evil.example:4568"), ("X-Cpt-Console", KEY)],
    ] {
        let r = handle(
            &c,
            KEY,
            PORT,
            &req("POST", "/api/review", &headers, Some(&round)),
        );
        assert_eq!(r.status, 403, "{headers:?}");
    }
    assert_eq!(t.rounds().len(), 2);

    // The rendered page: once, by a one-use address, sandboxed (no scripts run, nothing loads).
    let (st, f) = call(
        &c,
        "POST",
        "/api/review/frame",
        Some(&json!({ "compartment": "example-co", "work": t.work })),
    );
    assert_eq!(st, 200, "{f}");
    let frame = f["frame"].as_str().unwrap();
    let r = handle(&c, KEY, PORT, &req("GET", frame, &[("Host", &host)], None));
    assert_eq!(r.status, 200);
    assert_eq!(r.csp, FRAME_CSP);
    assert!(
        FRAME_CSP.starts_with("sandbox;")
            && FRAME_CSP.contains("default-src 'none'")
            && !FRAME_CSP.contains("script-src")
    );
    assert!(String::from_utf8_lossy(&r.body).contains("週次定例"));
    assert_eq!(
        handle(&c, KEY, PORT, &req("GET", frame, &[("Host", &host)], None)).status,
        404,
        "used once"
    );
    let page = handle(&c, KEY, PORT, &req("GET", "/", &[("Host", &host)], None));
    assert!(page.csp.contains("frame-src 'self'") && page.csp.contains("frame-ancestors 'none'"));

    // Without the drop source the console says what the label needs, and writes nothing.
    let t2 = T::new(false);
    let c2 = t2.console(true);
    let (st, e) = call(
        &c2,
        "GET",
        &format!("/api/review?compartment=example-co&work={}", t2.work),
        None,
    );
    assert!(
        st == 409
            && e["error"]
                .as_str()
                .unwrap()
                .contains("[intake.reviews] kind = \"drop\""),
        "{e}"
    );
    assert!(t2.rounds().is_empty());
}

#[test]
fn two_artifacts_with_one_file_name_keep_their_own_review_rounds() {
    let _s = serial();
    let t = T::new(true);
    fs::create_dir_all(t.root.join("b/work/summary")).unwrap();
    fs::write(t.root.join("b/work/summary/m1.md"), MINUTES).unwrap();
    let other = t.open("work/summary/m1.md");
    let c = t.console(true);

    assert_eq!(comment(&c, &t.work)["round"], 1);
    assert!(rounds_of(&view_of(&c, &other)).is_empty(), "the minutes' round is not the summary's");
    let r = comment(&c, &other);
    assert_eq!(
        (r["round"].as_u64(), r["file"].as_str()),
        (Some(1), Some(format!("inbox/reviews/{}", T::round_file(&other, 1)).as_str()))
    );
    assert_eq!(
        rounds_of(&view(&c, &t)),
        [(1, format!("inbox/reviews/{}", T::round_file(&t.work, 1)))]
    );

    // A round in the older name (no Work in it) counts for the Work its record names only.
    fs::write(
        t.root.join("b/inbox/reviews/m1--review-005.json"),
        json!({ "schema": "cpt.artifact-review/1", "round": 5, "work": t.work, "artifact": "work/minutes/m1.md", "comments": [], "edits": [] }).to_string(),
    )
    .unwrap();
    assert_eq!(rounds_of(&view(&c, &t)).len(), 2);
    assert_eq!(rounds_of(&view_of(&c, &other)).len(), 1);
    assert_eq!(comment(&c, &t.work)["round"], 6);
    assert_eq!(comment(&c, &other)["round"], 2);
}

#[test]
fn a_new_round_never_reuses_a_number_the_log_already_answered() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    // The rounds the log answered are gone from the inbox (its retention removed them).
    fs::write(
        t.root.join("b/work/minutes/m1.review-log.md"),
        "# m1 のレビュー対応\n\n## Round 1\n\n- C1：直した\n\n## Round 2\n\n- C1：直した\n",
    )
    .unwrap();
    assert!(t.rounds().is_empty());
    let r = comment(&c, &t.work);
    assert_eq!(r["round"], 3);
    let rs = view(&c, &t)["history"]["rounds"].clone();
    assert_eq!(
        (rs[0]["round"].as_u64(), rs[0]["answered"].as_bool()),
        (Some(3), Some(false)),
        "{rs}"
    );
}

#[cfg(unix)]
#[test]
fn a_rendered_page_swapped_for_a_link_is_not_served() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    fs::write(t.base.join("secret.html"), "<p>secret of another company</p>").unwrap();
    let (st, f) = call(
        &c,
        "POST",
        "/api/review/frame",
        Some(&json!({ "compartment": "example-co", "work": t.work })),
    );
    assert_eq!(st, 200, "{f}");
    // After the page was given its address, a link takes the rendered page's place.
    let page = t.root.join("b/work/minutes/m1.html");
    fs::remove_file(&page).unwrap();
    std::os::unix::fs::symlink(t.base.join("secret.html"), &page).unwrap();
    let host = format!("127.0.0.1:{PORT}");
    let r = handle(
        &c,
        KEY,
        PORT,
        &req("GET", f["frame"].as_str().unwrap(), &[("Host", &host)], None),
    );
    assert_eq!(r.status, 404);
    assert!(!String::from_utf8_lossy(&r.body).contains("secret of another company"));
}

#[test]
fn an_artifact_in_a_nested_compartment_is_not_reviewed_from_the_outer_one() {
    let _s = serial();
    let t = T::new(true);
    fs::create_dir_all(t.root.join("b/inner")).unwrap();
    fs::write(t.root.join("b/inner/x.md"), MINUTES).unwrap();
    let inner = t.open("inner/x.md");
    // The folder became a compartment of its own after the Work was opened.
    fs::write(
        t.root.join("b").join(cpt_client::layout::LABEL_FILE),
        "compartment = \"example-co\"\ninner = [\"inner\"]\n\n[intake.reviews]\nkind = \"drop\"\n",
    )
    .unwrap();
    fs::write(
        t.root.join("b/inner").join(cpt_client::layout::LABEL_FILE),
        "compartment = \"inner-co\"\n",
    )
    .unwrap();
    let c = t.console(true);
    let (st, e) = call(
        &c,
        "GET",
        &format!("/api/review?compartment=example-co&work={inner}"),
        None,
    );
    assert!(
        st == 409 && e["error"].as_str().unwrap().contains("nested"),
        "{e}"
    );
    // The outer compartment's own artifact is still reviewed.
    view(&c, &t);
}

#[test]
fn an_operator_file_changed_since_the_page_read_it_is_not_overwritten() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    let get = || {
        let (st, v) = call(&c, "GET", "/api/operator/file?file=models.toml", None);
        assert_eq!(st, 200, "{v}");
        v
    };
    let put = |text: &str, sha: &str| {
        let (st, v) = call(
            &c,
            "PUT",
            "/api/operator/file",
            Some(&json!({ "file": "models.toml", "text": text, "if_sha256": sha })),
        );
        assert_eq!(st, 200, "{v}");
        v
    };
    let none = get();
    assert_eq!((none["exists"].as_bool(), none["sha256"].as_str()), (Some(false), Some("")));
    let one = "[model.\"x\"]\ncontext = 1000\n";
    let saved = put(one, "");
    assert_eq!(saved["saved"], true, "{saved}");
    assert!(!saved["path"].as_str().unwrap().is_empty());
    let read = get();
    assert_eq!(read["sha256"], saved["sha256"]);

    // A page that read the file before it was written writes nothing over it.
    let stale = put("[model.\"x\"]\ncontext = 2000\n", "");
    assert_eq!(stale["saved"], false, "{stale}");
    assert!(stale["problems"][0].as_str().unwrap().contains("changed since it was read"), "{stale}");
    assert_eq!(get()["text"], one);
    // Read again, it is written.
    let again = put("[model.\"x\"]\ncontext = 2000\n", read["sha256"].as_str().unwrap());
    assert_eq!(again["saved"], true, "{again}");
}
