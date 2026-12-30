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
    places.into_iter().find(|p| p.is_file()).expect("cpt is not built: run cargo build -p cpt (or cargo test --workspace) first")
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
        for d in [root.join("common"), root.join("b/work/minutes"), base.join("config"), base.join("state")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt_client::layout::ROOT_FILE), "").unwrap();
        fs::write(root.join("common").join(cpt_client::layout::LABEL_FILE), "compartment = \"common\"\n").unwrap();
        let label = if reviews { "compartment = \"example-co\"\n\n[intake.reviews]\nkind = \"drop\"\n" } else { "compartment = \"example-co\"\n" };
        fs::write(root.join("b").join(cpt_client::layout::LABEL_FILE), label).unwrap();
        fs::write(root.join("b/work/minutes/m1.md"), MINUTES).unwrap();
        fs::write(
            root.join("b/work/minutes/m1.html"),
            "<!DOCTYPE html><html><head><style>h1{color:red}</style></head><body><h1>週次定例</h1><script>alert(1)</script></body></html>",
        )
        .unwrap();
        // HOME and cpt's folders are the test's: the console's cpt sees them too. None of
        // the caller's cpt variables (a session's) stay.
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("CPT_") {
                std::env::remove_var(k);
            }
        }
        std::env::set_var("HOME", &base);
        std::env::set_var(cpt_client::env::CONFIG_DIR, base.join("config"));
        std::env::set_var(cpt_client::env::STATE_DIR, base.join("state"));
        let mut me = T { _t: t, base, root, work: String::new() };
        me.work = me.open("work/minutes/m1.md");
        me
    }

    /// Open a Work in example-co whose artifact is `artifact`: its id.
    fn open(&self, artifact: &str) -> String {
        let (ok, out) = self.cpt(Some("b"), &["work", "open", "--goal", "minutes", "--artifact", artifact]);
        assert!(ok, "{out}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        v["work"].as_str().unwrap().to_owned()
    }

    /// The name of round `n` of Work `work`'s `m1.md`.
    fn round_file(work: &str, n: u32) -> String {
        format!("m1--{work}--review-{n:03}.json")
    }

    fn cpt(&self, dir: Option<&str>, args: &[&str]) -> (bool, String) {
        let o = cpt_client::Cpt::new(cpt_exe()).in_dir(dir.map_or(self.root.clone(), |d| self.root.join(d))).command(args).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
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
                person_until: None,
                refresh: None,
            },
            ext: Extensions::default(),
            blocked: vec![],
            refreshes: Default::default(),
        })
    }

    fn rounds(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root.join("b/inbox/reviews"))
            .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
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
        query: q.split('&').filter(|x| !x.is_empty()).map(|kv| kv.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).unwrap()).collect(),
        headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
    }
}

fn call(c: &RwLock<Console>, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let host = format!("127.0.0.1:{PORT}");
    let r = handle(c, KEY, PORT, &req(method, path, &[("Host", &host), ("X-Cpt-Console", KEY)], body));
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

/// A grant as `cpt console grant` keeps it, for this test process (there is no terminal
/// in tests). Only the accept check below uses it; the console runs cpt itself, so the
/// process parentage the grant checks is the real one.
fn plant_console_grant(t: &T, id: &str, secret: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let grant = json!({
        "id": id,
        "sha256": cpt_client::sha256_hex(secret.as_bytes()),
        "pid": std::process::id(),
        "pid_started": null,
        "root": t.root.canonicalize().unwrap(),
        "by": "person:test",
        "created": now,
        "expires": now + 3600,
    });
    let dir = t.base.join("state/console-grants");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{id}.json")), grant.to_string()).unwrap();
}

fn view(c: &RwLock<Console>, t: &T) -> Value {
    view_of(c, &t.work)
}

fn view_of(c: &RwLock<Console>, work: &str) -> Value {
    let (st, v) = call(c, "GET", &format!("/api/review?compartment=example-co&work={work}"), None);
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
    v["history"]["rounds"].as_array().unwrap().iter().map(|r| (r["round"].as_u64().unwrap(), r["file"].as_str().unwrap().to_owned())).collect()
}

fn line_of(v: &Value, text: &str) -> u64 {
    v["blocks"].as_array().unwrap().iter().find(|b| b["text"].as_str().unwrap().contains(text)).unwrap()["line"].as_u64().unwrap()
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
    assert!(v["rendered"]["sha256"].is_string(), "the rendered page beside it: {v}");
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
    assert_eq!((r1["round"].as_u64(), r1["file"].as_str()), (Some(1), Some(format!("inbox/reviews/{first}").as_str())));
    let rec: Value = serde_json::from_str(&fs::read_to_string(t.root.join("b/inbox/reviews").join(&first)).unwrap()).unwrap();
    assert_eq!(rec["schema"], "cpt.artifact-review/1");
    assert_eq!(rec["reviewer"], "person");
    assert_eq!(rec["artifact_sha256"], sha);
    assert_eq!(rec["edits"][0]["before"], "- 資料を来週出す [10:02]", "the line as the console read it");
    assert_eq!(rec["edits"][0]["after"], "- 資料を12月15日までに出す [10:02]");
    assert_eq!(rec["comments"][0]["context"], "星野さんが見積もりを送る [10:15]");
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
    assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(t.root.join("b/inbox/reviews").join(&first)).unwrap()).unwrap(), rec);

    // History and the rework note of the latest round; answered once the log says so.
    let (st, h) = call(&c, "GET", &format!("/api/review/history?compartment=example-co&work={}", t.work), None);
    assert_eq!(st, 200, "{h}");
    assert_eq!(h["schema"], "cpt.artifact-review-history/1");
    let rs = h["rounds"].as_array().unwrap();
    assert_eq!((rs[0]["comments"].as_u64(), rs[0]["edits"].as_u64(), rs[0]["answered"].as_bool()), (Some(1), Some(1), Some(false)));
    fs::write(t.root.join("b/work/minutes/m1.review-log.md"), "# m1 のレビュー対応\n\n## Round 1\n\n- 見積もり：上限を書いた\n").unwrap();
    let v = view(&c, &t);
    let rs = v["history"]["rounds"].as_array().unwrap();
    assert_eq!((rs[0]["answered"].as_bool(), rs[1]["answered"].as_bool()), (Some(true), Some(false)));
    let note = v["rework_note"].as_str().unwrap();
    assert!(note.contains(&format!("inbox/reviews/{}", T::round_file(&t.work, 2))) && note.contains("コメント1件") && note.contains("## Round 2"), "{note}");
    // The verdict stays the person's command, its note filled from the round.
    let review = v["actions"].as_array().unwrap().iter().find(|a| a["kind"] == "person").expect("the review form");
    assert_eq!(review["argv"], json!(["work", "review", t.work]));
    assert_eq!(review["fields"][1]["value"], note);

    // Intake takes the rounds in, and opens no Work for them: the one Work is reworked.
    let (ok, out) = t.cpt(None, &["intake", "poll", "--now"]);
    // One line of JSON outside a terminal (the poll's log has a line a run).
    assert!(ok && serde_json::from_str::<Value>(&out).is_ok_and(|v| v["sources"][0]["landed"] == 2), "{out}");
    let (_, list) = t.cpt(None, &["work", "list"]);
    assert_eq!(serde_json::from_str::<Value>(&list).unwrap()["items"].as_array().unwrap().len(), 1, "{list}");

    // Refused: a console that acts for no one; an artifact changed since it was read; a
    // quote not in its line; a line that is not a block; nothing to save.
    let nobody = t.console(false);
    let (st, e) = call(&nobody, "POST", "/api/review", Some(&round));
    assert!(st == 409 && e["error"].as_str().unwrap().contains("acts for no one"), "{e}");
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
    assert_eq!(bad(json!({ "comments": [], "edits": [{ "line": decided + 1, "text": "x" }] })).0, 409, "a table separator is not edited");
    assert_eq!(bad(json!({ "comments": [], "edits": [] })).0, 409);
    assert_eq!(bad(json!({ "comments": [{ "line": homework, "quote": "", "note": "a\u{0007}b" }], "edits": [] })).0, 409);
    assert_eq!(t.rounds().len(), 2, "nothing refused was written");

    // The API answers only with the key, only this host and page.
    let host = format!("127.0.0.1:{PORT}");
    for headers in [
        vec![("Host", host.as_str())],
        vec![("Host", host.as_str()), ("X-Cpt-Console", "ff")],
        vec![("Host", host.as_str()), ("X-Cpt-Console", KEY), ("Origin", "http://evil.example")],
        vec![("Host", "evil.example:4568"), ("X-Cpt-Console", KEY)],
    ] {
        let r = handle(&c, KEY, PORT, &req("POST", "/api/review", &headers, Some(&round)));
        assert_eq!(r.status, 403, "{headers:?}");
    }
    assert_eq!(t.rounds().len(), 2);

    // The rendered page: once, by a one-use address, sandboxed (no scripts run, nothing loads).
    let (st, f) = call(&c, "POST", "/api/review/frame", Some(&json!({ "compartment": "example-co", "work": t.work })));
    assert_eq!(st, 200, "{f}");
    let frame = f["frame"].as_str().unwrap();
    let r = handle(&c, KEY, PORT, &req("GET", frame, &[("Host", &host)], None));
    assert_eq!(r.status, 200);
    assert_eq!(r.csp, FRAME_CSP);
    assert!(FRAME_CSP.starts_with("sandbox;") && FRAME_CSP.contains("default-src 'none'") && !FRAME_CSP.contains("script-src"));
    assert!(String::from_utf8_lossy(&r.body).contains("週次定例"));
    assert_eq!(handle(&c, KEY, PORT, &req("GET", frame, &[("Host", &host)], None)).status, 404, "used once");
    let page = handle(&c, KEY, PORT, &req("GET", "/", &[("Host", &host)], None));
    assert!(page.csp.contains("frame-src 'self'") && page.csp.contains("frame-ancestors 'none'"));

    // Without the drop source the console says what the label needs, and writes nothing.
    let t2 = T::new(false);
    let c2 = t2.console(true);
    let (st, e) = call(&c2, "GET", &format!("/api/review?compartment=example-co&work={}", t2.work), None);
    assert!(st == 409 && e["error"].as_str().unwrap().contains("[intake.reviews] kind = \"drop\""), "{e}");
    assert!(t2.rounds().is_empty());
}

#[test]
fn an_extension_program_is_registered_and_in_effect_from_the_page() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    plant_console_grant(&t, "g-0a1b", secret);
    c.write().unwrap().source.person = Some(format!("g-0a1b.{secret}"));
    let program = std::env::current_exe().unwrap();
    let body = json!({
        "name": "desk",
        "title": "窓口",
        "program": program,
        "args": ["--settings", cpt_exe(), "panel"],
        "timeout": 120,
    });

    // A view-only console cannot write the governed registration.
    let nobody = t.console(false);
    let (_, refused) = call(&nobody, "POST", "/api/extensions/panel", Some(&json!({ "name": "desk", "program": "invalid" })));
    assert!(refused["problems"][0].as_str().unwrap().contains("acts for no one"), "{refused}");
    let (st, v) = call(&nobody, "POST", "/api/extensions/panel", Some(&body));
    assert_eq!((st, v["saved"].as_bool()), (200, Some(false)), "{v}");
    assert!(v["problems"][0].as_str().unwrap().contains("acts for no one"), "{v}");
    assert!(!t.base.join("config/ext/console.toml").is_file());

    // A console that has started once has already established cpt's extension baseline
    // (`cpt settings console` does that even when the registration itself is absent). Do
    // the same here, so this write is a change over accepted files rather than cpt's
    // first-use baseline.
    let (ok, out) = t.cpt(None, &["ext", "status"]);
    assert!(ok, "{out}");

    // The person's console writes it through cpt, and their own save is in effect at once.
    let (st, v) = call(&c, "POST", "/api/extensions/panel", Some(&body));
    assert_eq!((st, v["saved"].as_bool(), v["accept"].as_bool()), (200, Some(true), Some(false)), "{v}");
    let registration = t.base.join("config/ext/console.toml");
    let first = fs::read_to_string(&registration).unwrap();
    assert!(first.contains("[[panel]]") && first.contains("name = \"desk\"") && first.contains("timeout = 120"), "{first}");
    let sha = cpt_client::sha256_file(&program).unwrap();
    assert!(first.contains(&format!("sha256 = \"{sha}\"")), "{first}");
    let (st, inv) = call(&c, "GET", "/api/extensions", None);
    assert_eq!(st, 200, "{inv}");
    let desk = inv["panels"].as_array().unwrap().iter().find(|p| p["name"] == "desk").unwrap();
    assert_eq!(desk["state"], "active", "{inv}");
    assert_eq!(desk["program_state"], "matches", "{inv}");
    let (ok, settings) = t.cpt(None, &["settings", "console"]);
    assert!(ok && settings.contains("desk"), "{settings}");

    // The same name is not overwritten silently; an explicit replace is. Bad names,
    // relative programs and non-numeric timeouts are refused before anything is written.
    let before = fs::read_to_string(&registration).unwrap();
    let (_, v) = call(&c, "POST", "/api/extensions/panel", Some(&body));
    assert_eq!(v["saved"], false, "{v}");
    assert!(v["problems"][0].as_str().unwrap().contains("already registered"), "{v}");
    assert_eq!(fs::read_to_string(&registration).unwrap(), before);
    for patch in [json!({ "name": "Desk" }), json!({ "program": "target/debug/cpt-desk" }), json!({ "timeout": "soon" })] {
        let mut bad = body.clone();
        for (k, v) in patch.as_object().unwrap() {
            bad[k] = v.clone();
        }
        let (_, v) = call(&c, "POST", "/api/extensions/panel", Some(&bad));
        assert_eq!(v["saved"], false, "{patch}: {v}");
    }

    let mut again = body.clone();
    again["replace"] = json!(true);
    again["title"] = json!("窓口とスレッド");
    let (_, v) = call(&c, "POST", "/api/extensions/panel", Some(&again));
    assert_eq!(v["saved"], true, "{v}");
    let text = fs::read_to_string(&registration).unwrap();
    assert!(text.contains("title = \"窓口とスレッド\""), "{text}");
    assert_eq!(text.matches("name = \"desk\"").count(), 1, "{text}");

    // The two panels a layout needs can be written in one governed change, so one save
    // makes the pair usable. A repeated name inside that change is refused before writing.
    let pair = json!({
        "panels": [
            { "name": "desk-chat", "title": "会話", "program": program, "args": ["--settings", cpt_exe(), "panel", "chat"], "timeout": 120 },
            { "name": "desk-extra", "title": "補助", "program": program, "args": ["--settings", cpt_exe(), "panel"], "timeout": 120 },
        ]
    });
    let before_pair = fs::read_to_string(&registration).unwrap();
    let mut duplicated = pair.clone();
    duplicated["panels"][1]["name"] = json!("desk-chat");
    let (_, v) = call(&c, "POST", "/api/extensions/panels", Some(&duplicated));
    assert_eq!(v["saved"], false, "{v}");
    assert_eq!(fs::read_to_string(&registration).unwrap(), before_pair);
    let (_, v) = call(&c, "POST", "/api/extensions/panels", Some(&pair));
    assert_eq!(v["saved"], true, "{v}");
    let text = fs::read_to_string(&registration).unwrap();
    assert!(text.contains("name = \"desk-chat\"") && text.contains("name = \"desk-extra\""), "{text}");

    // Voice is the same governed registration. Saved over what a program wrote meanwhile, it
    // waits: the person is shown both, and cpt does not load them before the accept.
    let theirs = text.replace("title = \"補助\"", "title = \"差し替え\"");
    assert_ne!(theirs, text);
    fs::write(&registration, theirs).unwrap();
    let voice = json!({ "program": program, "args": ["--settings", cpt_exe(), "transcribe-utterance", "local"], "timeout": 60 });
    let (_, v) = call(&c, "POST", "/api/extensions/voice", Some(&voice));
    assert_eq!((v["saved"].as_bool(), v["accept"].as_bool()), (Some(true), Some(true)), "{v}");
    assert!(fs::read_to_string(&registration).unwrap().contains("[voice]"));
    let (ok, settings) = t.cpt(None, &["settings", "console"]);
    assert!(!ok && settings.contains("accept"), "{settings}");
    // What is asked is said item by item, and only what was shown is accepted.
    assert_eq!(call(&nobody, "GET", "/api/operator/changes", None).0, 409);
    let (st, shown) = call(&c, "GET", "/api/operator/changes", None);
    assert!(st == 200 && shown["files"][0]["file"] == "ext/console.toml", "{shown}");
    let said = shown["files"][0]["items"].to_string();
    assert!(said.contains("差し替え") && said.contains(program.to_str().unwrap()) && said.contains("voice"), "{said}");
    let accept =
        |fingerprint: &Value| json!({ "action": { "kind": "person", "label": "承認", "argv": ["ext", "accept", "--shown", fingerprint] }, "input": {} });
    let (st, v) = call(&c, "POST", "/api/act", Some(&accept(&json!("0".repeat(64)))));
    assert!(st == 409 && v["error"].as_str().unwrap().contains("changed after they were shown"), "{v}");
    let (st, v) = call(&c, "POST", "/api/act", Some(&accept(&shown["fingerprint"])));
    assert_eq!(st, 200, "{v}");
    let (ok, settings) = t.cpt(None, &["settings", "console"]);
    assert!(ok, "{settings}");
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["settings"]["panel"][0]["name"], "desk", "{settings}");
    assert_eq!(settings["settings"]["voice"]["command"].as_array().unwrap()[0].as_str(), program.to_str(), "{settings}");
}

#[test]
fn a_project_settings_form_is_discovered_installed_and_accepted_from_the_page() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    plant_console_grant(&t, "g-f012", secret);
    c.write().unwrap().source.person = Some(format!("g-f012.{secret}"));
    // Establish cpt's extension baseline, so the install below is a change the person accepts.
    let (ok, out) = t.cpt(None, &["ext", "status"]);
    assert!(ok, "{out}");

    let (st, avail) = call(&c, "GET", "/api/forms/available", None);
    assert_eq!(st, 200, "{avail}");
    let desk = avail["items"].as_array().unwrap().iter().find(|f| f["project"] == "desk").unwrap_or_else(|| panic!("{avail}"));
    assert_eq!(desk["state"], "not-installed", "{desk}");
    assert_eq!(desk["settings_file"], "ext/desk.toml", "{desk}");

    // View-only is refused before the governed file changes.
    let nobody = t.console(false);
    let (st, v) = call(&nobody, "POST", "/api/forms/install", Some(&json!({ "project": "desk" })));
    assert_eq!((st, v["saved"].as_bool()), (200, Some(false)), "{v}");

    let (st, v) = call(&c, "POST", "/api/forms/install", Some(&json!({ "project": "desk", "sha256": "0".repeat(64) })));
    assert_eq!((st, v["saved"].as_bool()), (200, Some(false)), "{v}");
    assert!(!t.base.join("config/ext/console/forms/desk.json").exists());

    let (st, v) = call(&c, "POST", "/api/forms/install", Some(&json!({ "project": "desk", "sha256": desk["sha256"] })));
    assert_eq!((st, v["saved"].as_bool(), v["accept"].as_bool()), (200, Some(true), Some(false)), "the person's own save is in effect: {v}");
    let registration = t.base.join("config/ext/console.toml");
    let text = fs::read_to_string(&registration).unwrap();
    assert!(text.contains("[[form]]") && text.contains("name = \"project-desk\"") && text.contains("console/forms/desk.json"), "{text}");
    let asset = t.base.join("config/ext/console/forms/desk.json");
    assert!(asset.is_file(), "the pinned form is installed beside the registration");
    let sha = cpt_client::sha256_file(&asset).unwrap();
    assert!(text.contains(&format!("sha256 = \"{sha}\"")), "{text}");

    let (st, forms) = call(&c, "GET", "/api/forms", None);
    assert_eq!(st, 200, "{forms}");
    let form = forms["items"].as_array().unwrap().iter().find(|f| f["name"] == "project-desk").unwrap_or_else(|| panic!("{forms}"));
    assert_eq!(form["form"]["file"], "ext/desk.toml", "{form}");
    let (st, avail) = call(&c, "GET", "/api/forms/available", None);
    assert_eq!(st, 200, "{avail}");
    let desk = avail["items"].as_array().unwrap().iter().find(|f| f["project"] == "desk").unwrap();
    assert_eq!(desk["state"], "current", "{desk}");

    // The form then writes desk's own settings as values: the compartment's folder, the
    // thread roles and the state scopes. An object the page drew but the person did not use
    // does not become an empty TOML table.
    let label = || {
        let (ok, out) = t.cpt(None, &["label", "show"]);
        assert!(ok, "{out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        v["items"].as_array().unwrap().iter().find(|l| l["compartment"] == "example-co").unwrap().clone()
    };
    let before = label();
    let ask = |c, body: Value| call(c, "POST", "/api/forms/project-desk/roles", Some(&body)).1;
    // The roles the form needs: nothing is written until the person has seen what widens,
    // and a console that acts for no one writes nothing.
    let v = ask(&nobody, json!({ "compartment": "example-co", "widen": true }));
    assert_eq!(v["saved"], false, "{v}");
    let v = ask(&c, json!({ "compartment": "example-co" }));
    assert!(v["saved"] == false && v["widens"].as_str().is_some_and(|w| w.contains("role")), "{v}");
    let v = ask(&c, json!({ "compartment": "no-such" }));
    assert!(v["saved"] == false && v["problems"][0].as_str().unwrap().contains("no compartment"), "{v}");
    assert_eq!(label(), before);
    let v = ask(&c, json!({ "compartment": "example-co", "widen": true }));
    assert_eq!(v["saved"], true, "{v}");
    let made = label();
    let coordinator = made["label"]["roles"].as_array().unwrap().iter().find(|r| r["name"] == "coordinator").unwrap_or_else(|| panic!("{made}"));
    assert_eq!((&coordinator["write"], &coordinator["shell"]), (&json!([]), &json!(false)), "{made}");
    // Made already: left as they are.
    let v = ask(&c, json!({ "compartment": "example-co", "widen": true }));
    assert_eq!((v["saved"].as_bool(), v["already"].as_bool()), (Some(false), Some(true)), "{v}");
    assert_eq!(label(), made);

    let sha = form["sha256"].as_str().unwrap_or_default().to_owned();
    let folder = t.root.join("b").canonicalize().unwrap().to_string_lossy().into_owned();
    let values = json!({
        "desks": { "example-co": { "folder": folder, "roles": ["writer"], "improve": {} } },
        "cpt": { "scopes": ["example-co"] },
    });
    let (st, v) = call(&c, "PUT", "/api/forms/project-desk", Some(&json!({ "values": values, "if_sha256": sha })));
    assert_eq!((st, v["saved"].as_bool(), v["accept"].as_bool()), (200, Some(true), Some(false)), "{v}");
    let settings = fs::read_to_string(t.base.join("config/ext/desk.toml")).unwrap();
    assert!(settings.contains("[desks.example-co]") && settings.contains("roles = [\"writer\"]"), "{settings}");
    assert!(settings.contains("[cpt]") && settings.contains("scopes = [\"example-co\"]"), "{settings}");
    assert!(!settings.contains("[improve]"), "{settings}");

    // Only what the person wrote: a change of someone else's to another file still waits,
    // is shown and not taken along by the next save.
    let models = t.base.join("config/models.toml");
    fs::write(&models, "[model.\"x\"]\ncontext = 1000\n").unwrap();
    let edit = |text: &str, was: &str| call(&c, "PUT", "/api/operator/file", Some(&json!({ "file": "budgets.toml", "text": text, "if_sha256": was }))).1;
    let v = edit("", "");
    assert_eq!((v["saved"].as_bool(), v["accept"].as_bool()), (Some(true), Some(false)), "{v}");
    // Nor is a save over bytes nobody accepted: that file is looked at whole.
    let was = cpt_client::sha256_file(&models).unwrap();
    let (_, v) = call(&c, "PUT", "/api/operator/file", Some(&json!({ "file": "models.toml", "text": "[model.\"x\"]\ncontext = 2000\n", "if_sha256": was })));
    assert_eq!((v["saved"].as_bool(), v["accept"].as_bool()), (Some(true), Some(true)), "{v}");
    let (_, st) = t.cpt(None, &["ext", "status"]);
    assert!(st.contains("models.toml") && !st.contains("budgets.toml"), "{st}");
    // While a change waits for accept, the form stays visible for review (disabled in the
    // page), rather than turning into "no forms". Accepting makes the same values active.
    let (st, forms) = call(&c, "GET", "/api/forms", None);
    assert_eq!(st, 200, "{forms}");
    let pending = forms["items"].as_array().unwrap().iter().find(|f| f["name"] == "project-desk").unwrap_or_else(|| panic!("{forms}"));
    assert_eq!((forms["accepted"].as_bool(), pending["values"]["desks"]["example-co"]["roles"][0].as_str()), (Some(false), Some("writer")), "{forms}");
    let (st, again) = call(&c, "PUT", "/api/forms/project-desk", Some(&json!({ "values": values, "if_sha256": forms["items"][0]["sha256"] })));
    assert_eq!(st, 200, "{again}");
    assert!(again["saved"] == false && again["problems"][0].as_str().unwrap().contains("waits for cpt ext accept"), "{again}");
    let (st, v) = call(&c, "POST", "/api/act", Some(&json!({ "action": { "kind": "person", "label": "承認", "argv": ["ext", "accept"] }, "input": {} })));
    assert_eq!(st, 200, "{v}");
    let (st, forms) = call(&c, "GET", "/api/forms", None);
    assert_eq!(st, 200, "{forms}");
    let active = forms["items"].as_array().unwrap().iter().find(|f| f["name"] == "project-desk").unwrap_or_else(|| panic!("{forms}"));
    assert_eq!((forms["accepted"].as_bool(), active["values"]["cpt"]["scopes"][0].as_str()), (Some(true), Some("example-co")), "{forms}");

    // Even an already loaded form must stop when an external edit needs approval.
    fs::write(&registration, format!("{text}\n# changed outside the console\n")).unwrap();
    let v = ask(&c, json!({ "compartment": "example-co", "widen": true }));
    assert!(v["saved"] == false && v["problems"][0].as_str().unwrap().contains("waits for cpt ext accept"), "{v}");
    let (_, stale) = call(&c, "PUT", "/api/forms/project-desk", Some(&json!({ "values": values, "if_sha256": active["sha256"] })));
    assert!(stale["saved"] == false && stale["problems"][0].as_str().unwrap().contains("waits for cpt ext accept"), "{stale}");
    assert_eq!(fs::read_to_string(t.base.join("config/ext/desk.toml")).unwrap(), settings);
}

#[test]
fn an_extension_is_set_up_and_in_effect_in_one_go() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    plant_console_grant(&t, "g-f013", secret);
    c.write().unwrap().source.person = Some(format!("g-f013.{secret}"));
    let (ok, out) = t.cpt(None, &["ext", "status"]);
    assert!(ok, "{out}");
    let (_, avail) = call(&c, "GET", "/api/forms/available", None);
    let desk = avail["items"].as_array().unwrap().iter().find(|f| f["project"] == "desk").unwrap();
    assert!(desk["form"]["schema"].is_object() && desk["settings"]["others"] == false, "{desk}");
    let roles = || {
        let (_, out) = t.cpt(None, &["label", "show"]);
        let v: Value = serde_json::from_str(&out).unwrap();
        v["items"].as_array().unwrap().iter().find(|l| l["compartment"] == "example-co").unwrap()["label"]["roles"].to_string()
    };
    let file = t.base.join("config/ext/desk.toml");
    let folder = t.root.join("b").canonicalize().unwrap().to_string_lossy().into_owned();
    let program = std::env::current_exe().unwrap();
    let ask = |c, more: Value| {
        let mut b = json!({ "project": "desk", "sha256": desk["sha256"], "compartments": ["example-co"], "if_sha256": desk["settings"]["sha256"],
            "values": { "desks": { "example-co": { "folder": folder, "roles": ["writer"] } }, "cpt": { "scopes": ["example-co"] } },
            "panels": [{ "name": "desk-x", "title": "Desk", "program": program, "args": ["panel"], "timeout": 60 }] });
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        call(c, "POST", "/api/forms/setup", Some(&b)).1
    };
    let before = roles();

    // Nothing is written by looking, for no one, before the widening is seen, or when any
    // part does not hold.
    let v = ask(&c, json!({ "check": true }));
    assert!(v["saved"] == false && v["roles"][0]["widens"].as_str().is_some_and(|w| w.contains("role")), "{v}");
    let nobody = t.console(false);
    for (who, more) in [
        (&nobody, json!({ "widen": true })),
        (&c, json!({})),
        (&c, json!({ "widen": true, "sha256": "0".repeat(64) })),
        (&c, json!({ "widen": true, "compartments": ["example-co", "no-such"] })),
        (&c, json!({ "widen": true, "values": { "desks": { "example-co": { "max_open": 0 } } } })),
        (&c, json!({ "widen": true, "if_sha256": "f".repeat(64) })),
        (&c, json!({ "widen": true, "panels": [{ "name": "desk-x", "program": file, "args": [] }] })),
    ] {
        let v = ask(who, more.clone());
        assert_eq!(v["saved"], false, "{more}: {v}");
        assert_eq!((roles(), file.exists()), (before.clone(), false), "{more}");
    }

    // The operator's own editor: a file that sets limits is looked at first, whoever writes it,
    // and the page is told why.
    let put = |file: &str, text: &str| call(&c, "PUT", "/api/operator/file", Some(&json!({ "file": file, "text": text, "if_sha256": "" }))).1;
    let v = put("filters.toml", "");
    assert_eq!((v["saved"].as_bool(), v["accept"].as_bool(), v["waits"].as_str()), (Some(true), Some(true), Some("guards")), "{v}");
    fs::remove_file(t.base.join("config/filters.toml")).unwrap();

    let v = ask(&c, json!({ "widen": true }));
    assert_eq!((v["saved"].as_bool(), v["accept"].as_bool()), (Some(true), Some(false)), "{v}");
    assert!(roles().contains("coordinator") && fs::read_to_string(&file).unwrap().contains("[desks.example-co]"));
    let registration = fs::read_to_string(t.base.join("config/ext/console.toml")).unwrap();
    assert!(registration.contains("project-desk") && registration.contains("desk-x"), "{registration}");
    let (_, forms) = call(&c, "GET", "/api/forms", None);
    let f = forms["items"].as_array().unwrap().iter().find(|f| f["name"] == "project-desk").unwrap_or_else(|| panic!("{forms}"));
    assert_eq!((forms["accepted"].as_bool(), f["values"]["desks"]["example-co"]["roles"][0].as_str()), (Some(true), Some("writer")), "{forms}");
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
    assert_eq!((r["round"].as_u64(), r["file"].as_str()), (Some(1), Some(format!("inbox/reviews/{}", T::round_file(&other, 1)).as_str())));
    assert_eq!(rounds_of(&view(&c, &t)), [(1, format!("inbox/reviews/{}", T::round_file(&t.work, 1)))]);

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
    fs::write(t.root.join("b/work/minutes/m1.review-log.md"), "# m1 のレビュー対応\n\n## Round 1\n\n- C1：直した\n\n## Round 2\n\n- C1：直した\n").unwrap();
    assert!(t.rounds().is_empty());
    let r = comment(&c, &t.work);
    assert_eq!(r["round"], 3);
    let rs = view(&c, &t)["history"]["rounds"].clone();
    assert_eq!((rs[0]["round"].as_u64(), rs[0]["answered"].as_bool()), (Some(3), Some(false)), "{rs}");
}

#[cfg(unix)]
#[test]
fn a_rendered_page_swapped_for_a_link_is_not_served() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    fs::write(t.base.join("secret.html"), "<p>secret of another company</p>").unwrap();
    let (st, f) = call(&c, "POST", "/api/review/frame", Some(&json!({ "compartment": "example-co", "work": t.work })));
    assert_eq!(st, 200, "{f}");
    // After the page was given its address, a link takes the rendered page's place.
    let page = t.root.join("b/work/minutes/m1.html");
    fs::remove_file(&page).unwrap();
    std::os::unix::fs::symlink(t.base.join("secret.html"), &page).unwrap();
    let host = format!("127.0.0.1:{PORT}");
    let r = handle(&c, KEY, PORT, &req("GET", f["frame"].as_str().unwrap(), &[("Host", &host)], None));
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
    fs::write(t.root.join("b/inner").join(cpt_client::layout::LABEL_FILE), "compartment = \"inner-co\"\n").unwrap();
    let c = t.console(true);
    let (st, e) = call(&c, "GET", &format!("/api/review?compartment=example-co&work={inner}"), None);
    assert!(st == 409 && e["error"].as_str().unwrap().contains("nested"), "{e}");
    // The outer compartment's own artifact is still reviewed.
    view(&c, &t);
}

#[test]
fn a_model_listing_without_a_window_is_written_and_cpt_agents_offers_it() {
    let _s = serial();
    let t = T::new(true);
    let c = t.console(true);
    let (st, v) = call(&c, "PUT", "/api/models", Some(&json!({ "model": "gpt-6.2", "agent": "codex", "tier": "deep" })));
    assert_eq!((st, v["saved"].clone()), (200, json!(true)), "{v}");
    let text = fs::read_to_string(t.base.join("config/models.toml")).unwrap();
    assert!(text.contains("agent = \"codex\"") && text.contains("tier = \"deep\"") && !text.contains("context"), "{text}");
    let (ok, out) = t.cpt(None, &["agents"]);
    assert!(ok, "{out}");
    let agents: Value = serde_json::from_str(&out).unwrap();
    let codex = agents["items"].as_array().unwrap().iter().find(|a| a["name"] == "codex").unwrap();
    let model = codex["models"].as_array().unwrap().iter().find(|m| m["model"] == "gpt-6.2").unwrap();
    assert_eq!(model["tier"], "deep");

    // The operator's file is still checked as cpt reads it: an unknown agent is not written.
    let before = fs::read_to_string(t.base.join("config/models.toml")).unwrap();
    let (st, v) = call(&c, "PUT", "/api/models", Some(&json!({ "model": "x", "agent": "not-an-agent" })));
    assert_eq!((st, v["saved"].clone()), (200, json!(false)), "{v}");
    assert_eq!(fs::read_to_string(t.base.join("config/models.toml")).unwrap(), before);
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
        let (st, v) = call(&c, "PUT", "/api/operator/file", Some(&json!({ "file": "models.toml", "text": text, "if_sha256": sha })));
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

#[test]
fn the_settings_guide_uses_the_selected_compartment_even_in_view_only_mode() {
    let _s = serial();
    let t = T::new(false);
    let c = t.console(false);
    let (status, guide) = call(&c, "GET", "/api/guide?compartment=example-co", None);
    assert_eq!(status, 200, "{guide}");
    assert_eq!(guide["schema"], "cpt.guide/1");
    assert_eq!(guide["stage"], "allow");
    assert_eq!(guide["compartment"], "example-co");
    assert_eq!(call(&c, "GET", "/api/guide?compartment=missing", None).0, 409);
}

#[test]
fn review_reports_input_drift_without_including_the_new_memo() {
    let _s = serial();
    let t = T::new(true);
    let label = r#"compartment = "example-co"
[intake.reviews]
kind = "drop"
[intake.notes]
kind = "drop"
[recipe.reply]
on = ["notes"]
goal = "Reply to {path}"
artifact = ["work/minutes/reply.md"]
"#;
    fs::write(t.root.join("b").join(cpt_client::layout::LABEL_FILE), label).unwrap();
    fs::create_dir_all(t.root.join("b/inbox/notes")).unwrap();
    let memo = t.root.join("b/inbox/notes/memo.md");
    fs::write(&memo, "first").unwrap();
    let poll = || {
        let (ok, out) = t.cpt(None, &["intake", "poll", "--now", "--no-run"]);
        assert!(ok, "{out}");
    };
    poll();
    fs::write(t.root.join("b/work/minutes/reply.md"), MINUTES).unwrap();
    let c = t.console(false);
    assert!(view_of(&c, "w2")["input_notice"].is_null());
    fs::write(&memo, "private-updated-memo").unwrap();
    poll();
    let v = view_of(&c, "w2");
    let notice = v["input_notice"].as_str().unwrap();
    assert!(notice.contains("変更") && notice.contains("重複"), "{notice}");
    assert!(!v.to_string().contains("private-updated-memo"));
    let new = view_of(&c, "w3");
    let notice = new["input_notice"].as_str().unwrap();
    assert!(notice.contains("一致") && notice.contains("重複") && !notice.contains("変更"), "{notice}");
}

#[cfg(unix)]
#[test]
fn queue_grading_checks_the_live_grant_and_serializes_competing_reviews() {
    use cpt_console::panels::{build, Ask};
    use std::os::unix::fs::PermissionsExt;
    let _s = serial();
    let t = T::new(true);
    let c = t.console(false);
    let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let wrapper = t.base.join("fixture");
    // Only Queue is synthetic. The actual cpt verifies the grant and locates config.
    std::os::unix::fs::symlink(cpt_exe(), t.base.join("real")).unwrap();
    fs::write(&wrapper,r#"#!/bin/sh
if [ "$1" = queue ]; then
  echo '{"schema":"cpt.queue/1","items":[{"tree":"demo","compartment":"example-co","id":"q1","created":10,"kind":"answer","from":"run:r1","title":"May we ship?","answer_attempt":"escalate"}]}'
else
  exec "$(dirname "$0")/real" "$@"
fi
"#).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    c.write().unwrap().source.exe = wrapper;
    let panel = || json!(build(&c.read().unwrap().source, &Ask { kind: "answer_metrics".into(), ..Default::default() }));
    let first = panel();
    let sample = &first["view"]["rows"][0]["detail"]["samples"][0];
    assert_eq!(sample["outcome"], "escalate", "{first}");
    let mut body = json!({"revision":sample["assessment"]["revision"],"review":{"sample":sample["sample"],"case":"c1","rubric":"rule1","reviewer":"op","evidence":"ref","grade":"appropriate"}});
    let post = |b: &Value| call(&c, "POST", "/api/queue/grade", Some(b));
    assert_eq!(post(&body).0, 409);
    // The text comes only to a console that acts for the person, and never in the panel.
    let ask = || call(&c, "POST", "/api/queue/question", Some(&json!({ "sample": body["review"]["sample"] })));
    assert_eq!(ask().0, 409);
    assert!(!first.to_string().contains("May we ship"));
    c.write().unwrap().source.person = Some(format!("g-0a1b.{secret}"));
    fs::create_dir_all(t.base.join("config")).unwrap();
    assert_eq!(post(&body).0, 409);
    assert!(!t.base.join("config/queue-grades.lock").exists());
    let refused = call(&c, "POST", "/api/queue/question", Some(&json!({ "sample": body["review"]["sample"] })));
    assert!(refused.0 == 409 && !refused.1.to_string().contains("May we ship"), "{refused:?}");
    plant_console_grant(&t, "g-0a1b", secret);
    let (code, q) = call(&c, "POST", "/api/queue/question", Some(&json!({ "sample": body["review"]["sample"] })));
    assert_eq!((code, &q["title"], &q["outcome"], &q["answer"]), (200, &json!("May we ship?"), &json!("escalate"), &Value::Null), "{q}");
    assert_eq!(q["revision"], body["revision"]);
    assert!(["case", "rubric", "evidence", "reviewer"].iter().all(|k| q["ids"][k].as_str().is_some_and(cpt_client::name::id_ok)), "{q}");
    body["review"]["grade"] = json!("correct");
    assert_eq!(post(&body).0, 409);
    body["review"]["grade"] = json!("appropriate");
    let responses = std::thread::scope(|s| {
        let one = s.spawn(|| post(&body));
        [post(&body), one.join().unwrap()]
    });
    let mut codes = responses.each_ref().map(|r| r.0);
    codes.sort();
    assert_eq!(codes, [200, 409], "{responses:?}");
    let saved = panel();
    let next = &saved["view"]["rows"][0]["detail"]["samples"][0];
    assert_eq!(next["grade"], "appropriate");
    body["revision"] = next["assessment"]["revision"].clone();
    body["review"]["grade"] = json!("uncertain");
    let grades = t.base.join("config/queue-grades.json");
    let before = fs::read(&grades).unwrap();
    fs::remove_file(t.base.join("state/console-grants/g-0a1b.json")).unwrap();
    assert_eq!(post(&body).0, 409);
    assert_eq!(fs::read(&grades).unwrap(), before);
    plant_console_grant(&t, "g-0a1b", secret);
    assert_eq!(post(&body).0, 200);
    assert_eq!(panel()["view"]["rows"][0]["detail"]["samples"][0]["grade"], "uncertain");
}
