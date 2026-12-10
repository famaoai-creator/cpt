//! A meeting's materials, taken only as the compartment's source ledger says: through a
//! connector's reads (`cpt act read`, here the read-only Box connector `cpt-box` on a
//! folder that answers like Box), only for the compartment whose label allows it, after the
//! person's yes when the ledger asks for one; landed in the compartment's drop source with
//! their hashes. And the meeting's glossary, made into the recognizer's prompt.
//!
//! `cpt-box` is another package's program: build the workspace first (`cargo build
//! --workspace`, which `cargo test --workspace` does).
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/meeting-minutes")
}

/// The read-only Box connector, built with the workspace.
fn cpt_box() -> PathBuf {
    let cpt = Path::new(env!("CARGO_BIN_EXE_cpt"));
    let mut places: Vec<PathBuf> = cpt.ancestors().skip(1).map(|d| d.join("cpt-box")).collect();
    places.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/cpt-box"));
    places.into_iter().find(|p| p.is_file()).expect("cpt-box is not built: run cargo build --workspace (or cargo build -p cpt-box) first")
}

const LEDGER: &str = r#"schema = "cpt.source-ledger/1"
name = "default"

[[source]]
kind = "meeting-deck"
what = "会議の資料"
how = "connector:box:box_search"
fetch = "box_download"
args = { query = "{title}", folder = "FOLDER" }
take = 3
fresh = "30d"
confirm = true

[[source]]
kind = "agenda"
what = "議題"
how = "connector:box:box_search"
fetch = "box_download"
args = { query = "議題 {date}" }
take = 1

[[source]]
kind = "proposal"
what = "共有された提案書"
how = "person"
"#;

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
        for d in [root.join("common"), root.join("b"), root.join("x"), config.join("ext"), state.clone(), base.join("box/content")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
        let label = |id: &str, allow: &str| format!("compartment = \"{id}\"\nallow = [{allow}]\n\n[intake.materials]\nkind = \"drop\"\n");
        fs::write(root.join("b/.label.toml"), label("example-co", "\"box\"")).unwrap();
        fs::write(root.join("x/.label.toml"), label("other-co", "")).unwrap();
        // A Box: folder 100 is example-co's grant; folder 200 is not.
        fs::write(
            base.join("box/items.json"),
            json!([
                { "id": "100", "type": "folder", "name": "会議資料" },
                { "id": "1001", "type": "file", "name": "週次定例 資料.pdf", "parent": "100", "modified_at": "2026-12-07T09:00:00+09:00", "size": 5 },
                { "id": "1002", "type": "file", "name": "議題 2026-12-10.txt", "parent": "100", "modified_at": "2026-12-09T09:00:00+09:00", "size": 6 },
                { "id": "200", "type": "folder", "name": "人事" },
                { "id": "2001", "type": "file", "name": "週次定例 人事.pdf", "parent": "200", "modified_at": "2026-12-07T09:00:00+09:00", "size": 4 }
            ])
            .to_string(),
        )
        .unwrap();
        fs::write(base.join("box/content/1001"), b"%PDF1").unwrap();
        fs::write(base.join("box/content/1002"), "議題1\n").unwrap();
        fs::write(base.join("box/content/2001"), b"HR!!").unwrap();
        fs::write(
            config.join("connections.toml"),
            format!(
                "[box]\nkind = \"connector\"\ncommand = \"{}\"\nenv = {{ CPT_BOX_TRANSPORT = \"dir:{}\", CPT_BOX_FOLDERS = \"100\" }}\n\
                 reads = [\"box_search\", \"box_download\"]\neffects = {{ \"box_share\" = \"reversible\" }}\n",
                cpt_box().display(),
                base.join("box").display()
            ),
        )
        .unwrap();
        fs::write(config.join("ext/materials-prep.toml"), "[cpt]\nscopes = [\"example-co\"]\n").unwrap();
        for c in ["example-co", "other-co"] {
            let spec = cpt::agenda::Spec {
                kind: Some("event".into()),
                title: Some("週次定例".into()),
                at: Some("2026-12-10T10:00:00+09:00".into()),
                end: Some("2026-12-10T11:00:00+09:00".into()),
                refs: Some(vec!["capture:w1".into()]),
                note: None,
            };
            cpt::agenda::add(&root, c, &spec, "person:t").unwrap();
        }
        T { _t: t, base, root, config, state }
    }

    fn env(&self, c: &mut Command) {
        c.current_dir(&self.root)
            .stdin(Stdio::null())
            .env("HOME", &self.base)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            // The connector's bridge fills secrets: the file store, as on a system with no OS store (Linux).
            .env("CPT_SECRET_BACKEND", "file")
            .env_remove("CPT_SESSION");
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
        c.args(args);
        self.env(&mut c);
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// materials-prep for a compartment and meeting w1: exit code, answer, all it printed.
    fn prep(&self, c: &str) -> (Option<i32>, Value, String) {
        let mut cmd = Command::new("python3");
        cmd.arg(kit_dir().join("bin/materials-prep.py")).args(["--cpt", env!("CARGO_BIN_EXE_cpt"), "--compartment", c, "--event", "w1"]);
        self.env(&mut cmd);
        let o = cmd.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    fn ledger(&self, c: &str, folder: &str) {
        let c = cpt::CompartmentId::new(c).unwrap();
        cpt::defs::put(&self.root, &c, &LEDGER.replace("FOLDER", folder), cpt::defs::Put::Add, "person:me").unwrap();
    }

    fn drop_files(&self, dir: &str) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root.join(dir).join("inbox/materials"))
            .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    fn log(&self) -> String {
        serde_json::to_string(&cpt::audit::read(&self.root, None, None).unwrap()).unwrap()
    }

    fn answer_queue(&self, qid: &str, word: &str) {
        cpt::queue::answer(&self.root, &self.state, &self.config, qid, word, "", "person:me", "terminal", 10).unwrap();
    }
}

#[test]
fn without_a_ledger_materials_prep_says_so_and_takes_nothing() {
    let t = T::new();
    let (code, v, all) = t.prep("example-co");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["status"], "no-ledger", "{all}");
    assert!(t.drop_files("b").is_empty(), "{:?}", t.drop_files("b"));
    assert!(!t.log().contains("act-read"), "nothing was read");
}

#[test]
fn a_source_that_needs_the_person_waits_in_the_queue_and_is_fetched_after_yes() {
    let t = T::new();
    t.ledger("example-co", "100");
    let (code, v, all) = t.prep("example-co");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["status"], "waiting", "{all}");
    let waiting = &v["waiting"][0];
    assert_eq!(waiting["kind"], "meeting-deck");
    // The deck waits; the agenda (no confirm) is in; the proposal is the person's to give.
    let files = t.drop_files("b");
    assert!(!files.iter().any(|f| f.contains("meeting-deck")), "{files:?}");
    assert!(files.iter().any(|f| f.contains("--agenda--")), "{files:?}");
    assert_eq!(v["ask_person"][0]["kind"], "proposal");
    // Asking again does not ask twice.
    let (_, again, _) = t.prep("example-co");
    assert_eq!(again["waiting"][0]["question"], waiting["question"]);

    t.answer_queue(waiting["question"].as_str().unwrap(), "yes");
    let (code, v, all) = t.prep("example-co");
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["status"], "done", "{all}");
    let deck = v["items"].as_array().unwrap().iter().find(|i| i["kind"] == "meeting-deck").expect("the deck");
    assert_eq!(deck["source_id"], "1001");
    assert_eq!(deck["connection"], "box");
    let path = t.root.join("b").join(deck["path"].as_str().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"%PDF1");
    assert_eq!(deck["sha256"], cpt::audit::sha256_hex(b"%PDF1"));
    // The record of the run is beside the files; the reads are logged by hash only.
    let manifest: Value = serde_json::from_str(&fs::read_to_string(t.root.join("b/inbox/materials/w1--materials.json")).unwrap()).unwrap();
    assert!(manifest["items"].as_array().unwrap().iter().any(|i| i["source_id"] == "1001" && i["sha256"] == deck["sha256"]));
    let log = t.log();
    assert!(log.contains("\"access\":\"act-read\"") && log.contains("answer_sha256"), "{log}");
    assert!(!log.contains("JVBERjE") && !log.contains("週次定例 資料"), "no answer text in the log");
    // Intake takes them in: the drop source lands the files with their hashes, opening no Work.
    let (ok, _, all) = t.cpt(&["intake", "poll", "--now"]);
    assert!(ok, "{all}");
    let log = t.log();
    assert!(log.contains(deck["sha256"].as_str().unwrap()), "the landed file's hash is logged: {log}");
    let (ok, works, all) = t.cpt(&["work", "list"]);
    assert!(ok && works["items"].as_array().is_some_and(|w| w.is_empty()), "materials open no Work: {all}");
}

#[test]
fn a_no_from_the_person_fetches_nothing() {
    let t = T::new();
    t.ledger("example-co", "100");
    let (_, v, _) = t.prep("example-co");
    t.answer_queue(v["waiting"][0]["question"].as_str().unwrap(), "no");
    let (_, v, all) = t.prep("example-co");
    assert_eq!(v["declined"][0]["kind"], "meeting-deck", "{all}");
    assert!(!t.drop_files("b").iter().any(|f| f.contains("meeting-deck")));
}

#[test]
fn another_compartment_reads_nothing_through_a_connector_its_label_does_not_allow() {
    let t = T::new();
    // other-co's own ledger names Box, but its label does not allow it, and materials-prep is
    // not registered for it: nothing is asked, searched or fetched.
    t.ledger("other-co", "100");
    let (code, v, all) = t.prep("other-co");
    assert_eq!(code, Some(2), "{all}");
    assert!(v["items"].as_array().unwrap().is_empty() && v["waiting"].as_array().unwrap().is_empty(), "{all}");
    assert!(t.drop_files("x").iter().all(|f| f.ends_with("--materials.json")), "{:?}", t.drop_files("x"));
    let (ok, _, all) = t.cpt(&["act", "read", "other-co", "--tool", "box:box_search", "--args", "{\"query\":\"週次\"}"]);
    assert!(!ok && all.contains("does not allow 'box'"), "{all}");
    // example-co's ledger is not other-co's: other-co without a ledger of its own takes nothing.
    let t = T::new();
    t.ledger("example-co", "100");
    let (_, v, all) = t.prep("other-co");
    assert_eq!(v["status"], "no-ledger", "{all}");
}

#[test]
fn act_read_calls_only_a_connector_s_reads_and_box_stays_in_the_granted_folder() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["act", "read", "example-co", "--tool", "box:box_search", "--args", "{\"query\":\"週次定例\"}"]);
    assert!(ok, "{all}");
    let ids: Vec<&str> = v["values"]["items"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
    assert_eq!(ids, ["1001"], "only the granted folder: {all}");
    for tool in ["box:box_share", "box:box_delete"] {
        let (ok, _, all) = t.cpt(&["act", "read", "example-co", "--tool", tool]);
        assert!(!ok && (all.contains("effects") || all.contains("not among its reads")), "{tool}: {all}");
    }
    // A ledger naming a folder outside the grant gets nothing from it.
    t.ledger("example-co", "200");
    let (_, v, _) = t.prep("example-co");
    t.answer_queue(v["waiting"][0]["question"].as_str().unwrap(), "yes");
    let (code, v, all) = t.prep("example-co");
    assert_eq!(code, Some(2), "{all}");
    assert!(
        v["errors"].as_array().unwrap().iter().any(|e| e["kind"] == "meeting-deck" && e["error"].as_str().unwrap().contains("not among the folders granted")),
        "{all}"
    );
    assert!(!t.drop_files("b").iter().any(|f| f.contains("人事")));
    // Nor can its file be fetched by id: Box refuses 2001, outside the grant, and its bytes
    // landed nowhere.
    let (ok, v, all) = t.cpt(&["act", "read", "example-co", "--tool", "box:box_download", "--args", "{\"id\":\"2001\"}", "--ext", "materials-prep"]);
    assert!(!ok && v["values"].is_null() && all.contains("file 2001 is outside the folders granted"), "{all}");
    let (ok, _, all) = t.cpt(&["act", "read", "example-co", "--tool", "box:box_download", "--args", "{\"id\":\"1001\"}", "--ext", "materials-prep"]);
    assert!(ok, "a granted file is fetched the same way: {all}");
    for f in t.drop_files("b") {
        assert_ne!(fs::read(t.root.join("b/inbox/materials").join(&f)).unwrap(), b"HR!!", "{f}");
    }
}

#[test]
fn the_meeting_hint_has_the_glossary_s_correct_forms_and_the_materials_words_within_its_limit() {
    let t = T::new();
    t.ledger("example-co", "100");
    let (_, v, _) = t.prep("example-co");
    t.answer_queue(v["waiting"][0]["question"].as_str().unwrap(), "yes");
    t.prep("example-co");
    let c = cpt::CompartmentId::new("example-co").unwrap();
    cpt::defs::put(&t.root, &c, &fs::read_to_string(kit_dir().join("examples/glossary.toml")).unwrap(), cpt::defs::Put::Add, "person:me").unwrap();
    let (_, g, _) = t.cpt(&["def", "show", "example-co", "cpt.glossary/1", "staff"]);
    fs::write(t.base.join("glossary.json"), g.to_string()).unwrap();
    let hint = |max: &str| {
        let o = Command::new("python3")
            .arg(kit_dir().join("bin/meeting-hint.py"))
            .args(["--glossary", t.base.join("glossary.json").to_str().unwrap()])
            .args(["--materials", t.root.join("b/inbox/materials/w1--materials.json").to_str().unwrap()])
            .args(["--out", t.base.join("hint.txt").to_str().unwrap(), "--max", max])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
        fs::read_to_string(t.base.join("hint.txt")).unwrap()
    };
    let text = hint("1024");
    assert!(text.starts_with("山田 星野 プロジェクト青葉"), "{text}");
    assert!(text.contains("週次定例"), "the meeting's title: {text}");
    assert!(!text.contains("やまだ"), "never the misheard form: {text}");
    let short = hint("10");
    assert!(short.trim_end().len() <= 10 && short.starts_with("山田"), "{short:?}");
}

#[test]
fn act_read_keeps_out_an_answer_a_filter_holds_and_names_the_program_that_asked() {
    let t = T::new();
    // A file name in the granted folder carries a key: the answer is kept out.
    let key = format!("sk-ant-{}", "a".repeat(30));
    fs::write(
        t.base.join("box/items.json"),
        json!([
            { "id": "100", "type": "folder", "name": "会議資料" },
            { "id": "1001", "type": "file", "name": format!("週次定例 {key}.pdf"), "parent": "100", "modified_at": "2026-12-07T09:00:00+09:00", "size": 5 }
        ])
        .to_string(),
    )
    .unwrap();
    // cpt's own filter marks it; an operator's filter that holds it keeps it out.
    let read = || t.cpt(&["act", "read", "example-co", "--tool", "box:box_search", "--args", "{\"query\":\"週次定例\"}"]);
    let (ok, v, all) = read();
    assert!(ok && v["flags"] == json!(["secret"]), "{all}");
    let prog = t.base.join("hold-all");
    fs::write(&prog, "#!/bin/sh\necho '{\"verdict\":\"hold\",\"findings\":[{\"kind\":\"confidential\"}]}'\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).unwrap();
    let sha = cpt::runtime::sha256_file(&prog).unwrap();
    fs::write(
        t.config.join("filters.toml"),
        format!("[filter.builtin]\nstages = [\"intake\"]\n[filter.conf]\ncommand = [\"{}\"]\nsha256 = \"{sha}\"\nstages = [\"intake\"]\n", prog.display()),
    )
    .unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let (ok, v, all) = read();
    assert!(!ok, "{all}");
    assert_eq!(v["outcome"], "filtered", "{all}");
    assert!(v["values"].is_null(), "{all}");
    assert!(v["error"].as_str().unwrap().contains("cpt filter pass example-co"), "{all}");
    assert!(!all.contains(&key), "the key is not printed: {all}");
    fs::remove_file(t.config.join("filters.toml")).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    // --ext names the program that asked; one not registered for the compartment is refused.
    let (_, _, all) = t.cpt(&["act", "read", "example-co", "--tool", "box:box_search", "--args", "{\"query\":\"x\"}", "--ext", "materials-prep"]);
    assert!(t.log().contains("program:materials-prep"), "{all}");
    // other-co now allows Box: it reads, but not as materials-prep, which is not registered for it.
    fs::write(t.root.join("x/.label.toml"), "compartment = \"other-co\"\nallow = [\"box\"]\n").unwrap();
    let args = ["--tool", "box:box_search", "--args", "{\"query\":\"週次定例\"}"];
    let (ok, _, all) = t.cpt(&[&["act", "read", "other-co"][..], &args].concat());
    assert!(ok, "{all}");
    let (ok, _, all) = t.cpt(&[&["act", "read", "other-co"][..], &args, &["--ext", "materials-prep"]].concat());
    assert!(!ok && all.contains("extension 'materials-prep' may not keep state for 'other-co'"), "{all}");
    let (ok, _, all) = t.cpt(&[&["act", "read", "example-co"][..], &args, &["--ext", "nobody"]].concat());
    assert!(!ok && all.contains("extension 'nobody' is not registered"), "{all}");
}

#[test]
fn materials_prep_passes_on_cpt_s_error_with_its_kind_and_needs_an_absolute_cpt() {
    let t = T::new();
    // A compartment cpt does not know: cpt's own kind and message, as one cpt.error/1 line.
    let (code, v, all) = t.prep("no-such-co");
    assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
    let line: Value = all.lines().rev().find_map(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    assert_eq!(line["schema"], "cpt.error/1", "{all}");
    assert_eq!(line["kind"], "not_found", "{all}");
    assert!(line["error"].as_str().unwrap().starts_with("cpt def list: ") && line["error"].as_str().unwrap().contains("no-such-co"), "{all}");
    // cpt named by a bare name: refused before anything runs.
    let mut cmd = Command::new("python3");
    cmd.arg(kit_dir().join("bin/materials-prep.py")).args(["--cpt", "cpt", "--compartment", "example-co", "--event", "w1"]);
    t.env(&mut cmd);
    let o = cmd.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.code() == Some(2) && o.stdout.is_empty() && err.contains("\"kind\": \"usage\"") && err.contains("absolute path"), "{err}");
}

#[test]
fn a_ledger_source_whose_take_is_not_a_whole_number_is_an_error_not_zero() {
    let t = T::new();
    let ledger = "schema = \"cpt.source-ledger/1\"\nname = \"default\"\n\n[[source]]\nkind = \"notes\"\nhow = \"file\"\nwhere = \"notes\"\ntake = \"three\"\n\n[[source]]\nkind = \"agenda\"\nhow = \"file\"\nwhere = \"notes\"\ntake = 1\n";
    fs::create_dir_all(t.root.join("b/notes")).unwrap();
    fs::write(t.root.join("b/notes/a.txt"), "a").unwrap();
    let c = cpt::CompartmentId::new("example-co").unwrap();
    cpt::defs::put(&t.root, &c, ledger, cpt::defs::Put::Add, "person:me").unwrap();
    let (code, v, all) = t.prep("example-co");
    assert_eq!(code, Some(2), "{all}");
    assert!(v["errors"].as_array().unwrap().iter().any(|e| e["kind"] == "notes" && e["error"].as_str().unwrap().contains("take")), "{all}");
    assert!(v["items"].as_array().unwrap().iter().any(|i| i["kind"] == "agenda" && i["path"] == "notes/a.txt"), "{all}");
}
