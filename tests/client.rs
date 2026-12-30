//! A program built on cpt, through crates/cpt-client: every answer of cpt (JSON, JSON lines,
//! text, bytes) is read through the client, with cpt's error kinds; its state (cpt.store/1)
//! is kept per compartment where the person registered it, its SQL cannot reach past its own
//! tables, a one-time approval is consumed once, a lease taken once; its questions (cpt.dialog/1) wait in the person's queue, a surface carries answers
//! but never the person's own or another compartment's.
use cpt_client::{Asked, Cpt, Question, Sql, Statement, OPERATOR};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;
use tree::w;

struct T {
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    _tmp: tempfile::TempDir,
}

impl T {
    fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("tree"), state: base.join("state"), config: base.join("config"), _tmp: tmp };
        w(&t.root.join(cpt::ROOT_FILE), "");
        for c in ["company-a", "company-b"] {
            w(&t.root.join(c).join(".label.toml"), &format!("compartment = \"{c}\"\nallow = []\n"));
        }
        fs::create_dir_all(&t.state).unwrap();
        w(&t.config.join("ext/workflow.toml"), "retries = 2\n\n[cpt]\nscopes = [\"company-a\", \"operator\"]\n");
        w(&t.config.join("ext/web.toml"), "[cpt]\nscopes = [\"company-a\"]\nsurface = true\n");
        w(&t.config.join("ext/wide.toml"), "[cpt]\nscopes = [\"*\"]\n");
        t
    }
    fn cpt(&self) -> Cpt {
        Cpt::new(env!("CARGO_BIN_EXE_cpt")).apart().in_dir(self.root.join("company-a")).env("CPT_STATE_DIR", &self.state).env("CPT_CONFIG_DIR", &self.config)
    }
    fn raw(&self, args: &[&str]) -> (bool, String) {
        let out = tree::cpt()
            .args(args)
            .current_dir(&self.root)
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

#[test]
fn a_programs_state_is_kept_per_compartment_and_its_sql_stays_in_its_own_tables() {
    let t = T::new();
    let cpt = t.cpt();
    assert_eq!(cpt.extension_settings("workflow").unwrap()["retries"], 2);
    let a = cpt.store("workflow", "company-a");
    assert_eq!(a.dialect().unwrap(), "sqlite");
    let v1 = Sql::per("CREATE TABLE attempts (ref TEXT PRIMARY KEY, phase TEXT NOT NULL)", "CREATE TABLE attempts (ref TEXT PRIMARY KEY, phase TEXT NOT NULL)");
    assert_eq!(a.migrate(&[(1, v1.clone())]).unwrap(), vec![1]);
    assert!(a.migrate(&[(1, v1.clone())]).unwrap().is_empty(), "applied once");
    // A step that ran may not change.
    let e = a.migrate(&[(1, Sql::same("CREATE TABLE attempts (ref TEXT)"))]).unwrap_err();
    assert!(e.message.contains("changed since it ran"), "{e}");
    assert_eq!(a.exec(Sql::sqlite("INSERT INTO attempts VALUES (?1, 'planned')"), &[json!("w1:1")]).unwrap(), 1);

    // A one-time approval: consumed once.
    let launch = || {
        a.tx(&[Statement::new(Sql::per(
            "UPDATE attempts SET phase = 'launching' WHERE ref = ?1 AND phase = 'planned'",
            "UPDATE attempts SET phase = 'launching' WHERE ref = $1 AND phase = 'planned'",
        ))
        .param("w1:1")
        .changed(1)])
            .unwrap()
    };
    assert!(launch().committed);
    let again = launch();
    assert!(!again.committed && again.failed.is_some());
    // Several statements, all or nothing.
    let both = a
        .tx(&[
            Statement::new(Sql::sqlite("INSERT INTO attempts VALUES ('w2:1', 'planned')")),
            Statement::new(Sql::sqlite("SELECT 1 FROM attempts WHERE ref = 'w9'")).rows(true),
        ])
        .unwrap();
    assert!(!both.committed);
    assert!(a.query(Sql::sqlite("SELECT * FROM attempts WHERE ref = 'w2:1'"), &[]).unwrap().is_empty(), "rolled back");
    let rows = a.query(Sql::sqlite("WITH RECURSIVE n(x) AS (SELECT 1 UNION SELECT x + 1 FROM n WHERE x < 3) SELECT count(*) AS c FROM n"), &[]).unwrap();
    assert_eq!(rows[0]["c"], 3);

    // Its SQL stays in its own tables.
    for bad in ["ATTACH DATABASE 'x.db' AS x", "PRAGMA journal_mode = DELETE", "DELETE FROM cpt_migrations", "CREATE VIRTUAL TABLE v USING fts5(x)", "BEGIN"] {
        let e = a.exec(Sql::same(bad), &[]).unwrap_err();
        assert_eq!(e.kind, "refused", "{bad}: {e}");
    }
    assert!(a.query(Sql::same("DELETE FROM attempts"), &[]).is_err(), "a query only reads");
    assert!(a.query(Sql::same("SELECT * FROM cpt_kv"), &[]).is_err());
    // No SQL for the backend: refused by name (a postgres-only statement on sqlite).
    let e = a.exec(Sql::postgres("SELECT 1"), &[]);
    assert!(e.unwrap_err().message.contains("no SQL for the sqlite backend"));

    // Another compartment's state is another database: company-a's tables are not there.
    let e = cpt.store("workflow", "company-b").query(Sql::same("SELECT 1"), &[]).unwrap_err();
    assert!(e.message.contains("may not keep state for 'company-b'"), "{e}");
    let wide = |scope: &str| cpt.store("wide", scope);
    wide("company-a").migrate(&[(1, v1)]).unwrap();
    assert!(wide("company-b").query(Sql::same("SELECT * FROM attempts"), &[]).unwrap_err().message.contains("no such table"));
    assert!(wide("company-c").query(Sql::same("SELECT 1"), &[]).unwrap_err().message.contains("no compartment 'company-c'"));
    // Not registered: nothing.
    assert_eq!(t.cpt().store("other", "company-a").query(Sql::same("SELECT 1"), &[]).unwrap_err().kind, "not_found");
    // "*" is every compartment, not the operator's scope.
    assert!(wide(OPERATOR).get("k").unwrap_err().message.contains("may not keep state for the operator"));

    // Without tables: a key-value table, and a lease taken once.
    let lease = a.cas("lease/w1", &json!({ "by": "run-1" }), 0).unwrap();
    assert_eq!(lease, Some(1));
    assert_eq!(a.cas("lease/w1", &json!({ "by": "run-2" }), 0).unwrap(), None, "taken once");
    assert_eq!(a.get("lease/w1").unwrap().value, Some(json!({ "by": "run-1" })));
    assert_eq!(a.list("lease/").unwrap().len(), 1);

    // Writes are in the audit log, without their values.
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert!(log.contains("\"tool\":\"cpt store\"") && !log.contains("w1:1"));
}

#[test]
fn migrations_that_start_together_are_serialized_per_database() {
    let t = T::new();
    use cpt::store::Backend;
    // Several statements in one step widen the window in which a second migrator, having
    // read the migration table before the first committed, would try the same CREATE TABLE.
    let sql = (0..40).map(|n| format!("CREATE TABLE item_{n} (id INTEGER PRIMARY KEY)")).collect::<Vec<_>>().join("; ");
    let steps = vec![(1, sql)];
    let workers = 8;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(workers));
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let state = t.state.clone();
            let barrier = barrier.clone();
            let steps = steps.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let db = cpt::store::Sqlite::open(&state, "race", "company-a");
                // Wait even on an open error so no other worker is stranded.
                barrier.wait();
                db?.migrate(&steps)
            })
        })
        .collect();
    let mut applied = Vec::new();
    for h in handles {
        let answer = h.join().unwrap().unwrap();
        applied.push(answer["applied"].as_array().unwrap().len());
    }
    assert_eq!(applied.iter().filter(|n| **n == 1).count(), 1, "one migrator applies the step: {applied:?}");
    assert_eq!(applied.iter().filter(|n| **n == 0).count(), workers - 1, "the rest see it as applied: {applied:?}");
}

#[test]
fn every_shape_of_answer_goes_through_the_client_and_its_errors_keep_their_kind() {
    let t = T::new();
    let cpt = t.cpt();
    // One JSON document per line: each checked as it comes.
    let rows: Vec<_> = cpt.lines(&["knowledge", "snapshot"], "cpt.knowledge-snapshot/1", 1 << 20).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!((rows[0]["kind"].clone(), rows[0]["compartment"].clone()), (json!("scope"), json!("company-a")), "{rows:?}");
    // A line that is not the schema stops it: the last item is the error.
    let mut other = cpt.lines(&["knowledge", "snapshot"], "cpt.other/1", 1 << 20).unwrap();
    assert_eq!(other.next().unwrap().unwrap_err().kind, "protocol");
    assert!(other.next().is_none());
    // A line longer than the bound, too.
    let e = cpt.lines(&["knowledge", "snapshot"], "cpt.knowledge-snapshot/1", 8).unwrap().find_map(Result::err).unwrap();
    assert!(e.kind == "protocol" && e.message.contains("longer than 8 bytes"), "{e}");
    // cpt's failure comes last, with its kind.
    let e = cpt.lines(&["knowledge", "snapshot", "--bogus"], "cpt.knowledge-snapshot/1", 1 << 20).unwrap().find_map(Result::err).unwrap();
    assert_eq!(e.kind, "usage", "{e}");

    // A request on standard input, its answer bounded.
    let s = json!({ "schema": "cpt.store/1", "op": "kv.put", "ext": "workflow", "scope": "company-a", "key": "k", "value": "v" });
    assert_eq!(cpt.send_bounded(&["store"], &s, "cpt.store/1", 1 << 10).unwrap().value["committed"], true);
    assert_eq!(cpt.send_bounded(&["store"], &s, "cpt.store/1", 4).unwrap_err().kind, "protocol");
    assert_eq!(cpt.send_bounded(&["store"], &json!({ "schema": "cpt.store/1" }), "cpt.store/1", 1 << 10).unwrap_err().kind, "usage");

    // Text.
    assert!(cpt.call_text(&["--version"], 1 << 10).unwrap().starts_with("cpt "));
    // A text command cpt refuses: its kind, not its words.
    let e = cpt.clone().in_dir(&t.root).call_text(&["new", "company-c"], 1 << 10).unwrap_err();
    assert_eq!(e.kind, "people_only", "{e}");

    // Bytes: the client's command, and cpt's failure read from what it wrote.
    let out = cpt.command(&["knowledge", "snapshot", "--bogus"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(cpt_client::failure(out.status.code(), &out.stderr).kind, "usage");
    let out = cpt.command(&["ext", "files"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(Cpt::answer(out, "cpt.ext-files/1").unwrap().value["config"].as_str().map(PathBuf::from), Some(t.config.clone()));

    // On tokio too.
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let a = cpt.call_async(&["ext", "files"], "cpt.ext-files/1", 1 << 20).await.unwrap();
        assert_eq!(a.value["config"].as_str().map(PathBuf::from), Some(t.config.clone()));
        assert_eq!(cpt.call_async(&["ext", "files"], "cpt.ext-files/1", 4).await.unwrap_err().kind, "protocol");
        assert_eq!(cpt.call_async(&["settings", "nobody"], "cpt.settings/1", 1 << 20).await.unwrap_err().kind, "not_found");
        let out = cpt.async_command(&["knowledge", "snapshot", "--bogus"]).stdin(Stdio::null()).output().await.unwrap();
        assert_eq!(cpt_client::failure(out.status.code(), &out.stderr).kind, "usage");
    });
}

#[test]
fn the_clients_variable_names_are_the_ones_cpt_reads() {
    use cpt_client::env;
    // The ones cpt names as constants.
    assert_eq!(env::CONSOLE_GRANT, cpt::console::ENV);
    assert_eq!(env::ROOT, cpt::hook::ROOT_ENV);
    assert_eq!(env::ROLE, cpt::label::ROLE_ENV);
    assert_eq!(env::AGENT_HOME, cpt::run::AGENT_HOME_ENV);
    assert_eq!(env::ERROR_FILE, cpt::error::ERROR_FILE_ENV);
    // A session's own: with any of them, cpt takes the call for a session's (which has no store).
    let t = T::new();
    for var in [env::SESSION, env::RUN, env::ROOT, env::ROLE, env::AGENT_HOME] {
        let e = t.cpt().env(var, "company-a").store("workflow", "company-a").get("k").unwrap_err();
        assert!(e.message.contains("not for a session"), "{var}: {e}");
    }
    assert!(t.cpt().store("workflow", "company-a").get("k").is_ok());
}

#[test]
fn the_key_value_table_and_compare_and_swap() {
    let t = T::new();
    let s = t.cpt().store("workflow", OPERATOR);
    assert_eq!(s.cas("lease/w1", &json!({ "by": "x" }), 0).unwrap(), Some(1));
    assert_eq!(s.cas("lease/w1", &json!({ "by": "y" }), 0).unwrap(), None, "taken");
    let kv = s.get("lease/w1").unwrap();
    assert_eq!((kv.value.unwrap()["by"].clone(), kv.version), (json!("x"), 1));
    assert_eq!(s.cas("lease/w1", &json!({ "by": "y" }), 1).unwrap(), Some(2));
    s.put("lease/w2", &json!(true)).unwrap();
    s.put("other", &json!(1)).unwrap();
    let keys: Vec<String> = s.list("lease/").unwrap().into_iter().map(|x| x.0).collect();
    assert_eq!(keys, vec!["lease/w1", "lease/w2"]);
    assert!(s.delete("lease/w1").unwrap());
    assert_eq!(s.get("lease/w1").unwrap().version, 0);
}

#[test]
fn questions_wait_for_the_person_and_a_surface_carries_only_what_it_may() {
    let t = T::new();
    let d = t.cpt().dialog("workflow");
    let Asked::Queued { id: q1 } = d.ask("company-a", &Question::confirm("Run w1 now?")).unwrap() else { panic!() };
    let Asked::Queued { id: q2 } = d.ask("company-a", &Question::choose("Which plan?", &["A", "B"]).person_only()).unwrap() else { panic!() };
    let Asked::Queued { id: q3 } = d.ask("company-a", &Question::choose("What does company-b's draft say?", &["private-a", "private-b"]).carries()).unwrap()
    else {
        panic!()
    };
    let Asked::Queued { id: q4 } = d.ask("company-a", &Question::text("Why?")).unwrap() else { panic!() };
    assert!(d.ask("company-b", &Question::confirm("x")).is_err(), "not its scope");
    assert!(d.ask("company-a", &Question::choose("x", &["only"])).is_err());

    // The person's queue has them.
    let (ok, out) = t.raw(&["queue"]);
    assert!(ok && out.contains("Run w1 now?") && out.contains("ext:workflow"), "{out}");

    // A surface shows them, without another compartment's information.
    let web = t.cpt().dialog("web");
    let items = web.pending().unwrap();
    assert_eq!(items.len(), 4);
    let of = |id: &str| items.iter().find(|x| x["id"] == id).unwrap().clone();
    assert_eq!(of(&q1)["kind"], "confirm");
    assert_eq!(of(&q2)["answerable"], false);
    assert_eq!(of(&q2)["options"], json!(["a", "b"]));
    assert_eq!(of(&q3)["options"], json!([]));
    assert!(!items.iter().any(|item| item.to_string().contains("private-")));
    assert!(of(&q3)["prompt"].is_null() && of(&q3)["answerable"] == false);

    assert_eq!(web.answer(&q1, "maybe", "").unwrap_err().kind, "usage");
    assert!(matches!(web.answer(&q1, "YES", "").unwrap(), Asked::Answered { value, via, .. } if value == "yes" && via == "ext:web"));
    assert_eq!(web.answer(&q2, "a", "").unwrap_err().kind, "refused");
    assert_eq!(web.answer(&q3, "x", "").unwrap_err().kind, "refused");
    assert!(matches!(web.answer(&q4, "Because", "it is due").unwrap(), Asked::Answered { value, .. } if value == "Because it is due"));
    // The asker reads the answer.
    assert!(matches!(d.status(&q1).unwrap(), Asked::Answered { value, .. } if value == "yes"));
    assert!(matches!(d.status(&q2).unwrap(), Asked::Queued { .. }));
    // Not a surface; not someone else's question.
    assert_eq!(d.pending().unwrap_err().kind, "refused");
    assert_eq!(web.status(&q1).unwrap_err().kind, "not_found");
}

#[test]
fn queued_terminal_text_keeps_the_first_word_out_of_the_decision_log() {
    let t = T::new();
    let d = t.cpt().dialog("workflow");
    let Asked::Queued { id } = d.ask("company-a", &Question::text("Where?").person_only()).unwrap() else { panic!() };
    let result = cpt::queue::answer(&t.root, &t.state, &t.config, &id, "CaseSensitive", "Folder", "person:test", "terminal", 42).unwrap();
    assert_eq!(result["word"], "");
    assert!(matches!(d.status(&id).unwrap(), Asked::Answered { value, .. } if value == "CaseSensitive Folder"));
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|e| e["event"] == "answered" && e["question"] == id && e["word"] == ""));
}

#[test]
fn a_session_has_no_store_and_a_changed_registration_stops_unattended_use() {
    let t = T::new();
    let out = tree::cpt()
        .args(["store"])
        .current_dir(&t.root)
        .env("CPT_RUN", "r1")
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("not for a session"), "{}", String::from_utf8_lossy(&out.stderr));
    // First use accepts the registrations as they are; a change afterwards stops it.
    let s = t.cpt().store("workflow", "company-a");
    s.put("k", &json!(1)).unwrap();
    w(&t.config.join("ext/workflow.toml"), "[cpt]\nscopes = [\"*\", \"operator\"]\n");
    let e = s.put("k", &json!(2)).unwrap_err();
    assert!(e.message.contains("cpt ext accept"), "{e}");
    let (ok, out) = t.raw(&["ext", "list"]);
    assert!(ok && out.contains("\"client\"") && out.contains("\"surface\""), "{out}");
}

#[test]
fn the_person_at_a_terminal_answers_at_once() {
    // The library side of a terminal answer (cpt reads the person's line).
    let t = T::new();
    let reg = cpt::store::registered(&t.config, "workflow").unwrap();
    let r: cpt::dialog::Request =
        serde_json::from_value(json!({ "schema": "cpt.dialog/1", "op": "ask", "ext": "workflow", "scope": "company-a", "kind": "choose", "options": ["a", "b"], "prompt": "Which?", "person_only": true }))
            .unwrap();
    let q = cpt::dialog::put(&t.root, &t.state, &reg, &r, 1).unwrap();
    let mut out = Vec::new();
    let v = cpt::dialog::at_terminal(&t.root, &t.state, &t.config, &q, "P", &mut "c\nB\n".as_bytes(), &mut out, 1).unwrap().unwrap();
    assert_eq!((v["value"].clone(), v["answer"]["via"].clone()), (json!("b"), json!("terminal")));
    assert!(String::from_utf8_lossy(&out).contains("one of: a, b"));
    // No line: it stays queued.
    let q = cpt::dialog::put(&t.root, &t.state, &reg, &r, 1).unwrap();
    assert!(cpt::dialog::at_terminal(&t.root, &t.state, &t.config, &q, "P", &mut "".as_bytes(), &mut Vec::new(), 1).unwrap().is_none());
}

#[test]
fn a_compartments_state_is_its_trees_and_the_operators_is_shared_unless_asked() {
    let t = T::new();
    let second = t.root.with_file_name("second-tree");
    w(&second.join(cpt::ROOT_FILE), "");
    w(&second.join("company-a/.label.toml"), "compartment = \"company-a\"\n");
    let first_client = t.cpt();
    let second_client = t.cpt().in_dir(second.join("company-a"));
    // A compartment: per tree, asked or not.
    let first = first_client.store("workflow", "company-a");
    let second = second_client.store("workflow", "company-a");
    first.put("entry", &json!("first")).unwrap();
    assert_eq!(second.get("entry").unwrap().value, None);
    second.put("entry", &json!("second")).unwrap();
    assert_eq!(first.get("entry").unwrap().value, Some(json!("first")));
    assert_eq!(first_client.store("workflow", "company-a").tree_local().get("entry").unwrap().value, Some(json!("first")));
    // The operator's: one for the machine, unless the program keeps it per tree.
    first_client.store("workflow", OPERATOR).put("o", &json!(1)).unwrap();
    assert_eq!(second_client.store("workflow", OPERATOR).get("o").unwrap().value, Some(json!(1)));
    assert_eq!(second_client.store("workflow", OPERATOR).tree_local().get("o").unwrap().value, None);
}

#[test]
fn referenced_notices_are_retried_once_and_stay_in_their_tree() {
    let t = T::new();
    let first = t.cpt();
    let second = t.root.with_file_name("second-tree");
    w(&second.join(cpt::ROOT_FILE), "");
    w(&second.join("company-a/.label.toml"), "compartment = \"company-a\"\n");
    let second = t.cpt().in_dir(second.join("company-a"));

    let notice = first.dialog("workflow").inform_once("company-a", "review:w1", "Review w1").unwrap();
    assert_eq!(first.dialog("workflow").inform_once("company-a", "review:w1", "Review w1").unwrap(), notice);
    assert!(first.dialog("workflow").inform_once("company-a", "review:w1", "Other content").is_err());
    assert_eq!(first.dialog("web").pending().unwrap().len(), 1);
    assert!(second.dialog("web").pending().unwrap().is_empty());
    let Asked::Queued { id } = notice else { panic!("expected queued notice") };
    assert!(second.dialog("workflow").status(&id).is_err());
    assert!(first.dialog("web").answer(&id, "yes", "").is_err());
    // A question without a reference is its tree's too, and each ask is a new question.
    let Asked::Queued { id: q } = first.dialog("workflow").ask("company-a", &Question::confirm("Go?")).unwrap() else { panic!() };
    let Asked::Queued { id: q2 } = first.dialog("workflow").ask("company-a", &Question::confirm("Go?")).unwrap() else { panic!() };
    assert_ne!(q, q2);
    assert!(second.dialog("web").pending().unwrap().is_empty());
    assert!(second.dialog("web").answer(&q, "yes", "").is_err());
    assert!(second.dialog("workflow").status(&q).is_err());
    assert!(matches!(first.dialog("web").answer(&q, "yes", "").unwrap(), Asked::Answered { .. }));
}

#[test]
fn the_clients_layout_rule_is_cpts() {
    // cpt-client's layout (used where cpt cannot be called, as in a gate) against `cpt which`.
    let t = T::new();
    let outside = t.root.with_file_name("outside");
    fs::create_dir_all(&outside).unwrap();
    let loose = t.root.with_file_name("loose");
    w(&loose.join(".label.toml"), "compartment = \"loose\"\nallow = []\n");
    w(&t.root.join("company-a/sub/.cpt-root.toml"), "");
    fs::create_dir_all(t.root.join("unlabeled")).unwrap();
    for dir in [t.root.join("company-a"), t.root.join("company-a/sub"), t.root.join("unlabeled"), t.root.clone(), outside.clone()] {
        let out = tree::cpt().args(["which"]).arg(&dir).current_dir(&t.root).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let cpt_root = v["root"].as_str().map(PathBuf::from);
        assert_eq!(cpt_client::layout::managed_root(&dir).unwrap(), cpt_root, "{}", dir.display());
        assert_eq!(cpt_client::layout::ruled_by_cpt(&dir).unwrap(), cpt_root.is_some(), "{}", dir.display());
    }
    // A root file further down is an ordinary file; the tree's root is the outermost.
    assert!(cpt_client::layout::is_managed_root(&t.root).unwrap());
    assert!(!cpt_client::layout::is_managed_root(&t.root.join("company-a/sub")).unwrap());
    // A label outside every tree: an error to cpt, and still no operator's folder.
    let out = tree::cpt().args(["which"]).arg(&loose).output().unwrap();
    assert!(!out.status.success());
    assert!(cpt_client::layout::ruled_by_cpt(&loose).unwrap());
    assert_eq!(cpt_client::layout::managed_root(&loose).unwrap(), None);
}

#[test]
fn a_registration_read_for_a_use_is_used_only_as_the_person_accepted_it() {
    let t = T::new();
    // First use: taken as it is.
    cpt::ext::standing(None, &t.config, &t.state).unwrap();
    let reg = cpt::store::registered(&t.config, "workflow").unwrap();
    assert!(cpt::ext::registration_accepted(&t.state, &reg, false).is_ok());
    // Changed after cpt compared the operator's files: what runs on its own does not use it,
    // the person at a terminal goes on.
    w(&t.config.join("ext/workflow.toml"), "[cpt]\nscopes = [\"*\", \"operator\"]\n");
    let changed = cpt::store::registered(&t.config, "workflow").unwrap();
    let e = cpt::ext::registration_accepted(&t.state, &changed, false).unwrap_err();
    assert!(e.message.contains("cpt ext accept") && e.kind == cpt::ErrorKind::Refused, "{e}");
    assert!(cpt::ext::registration_accepted(&t.state, &changed, true).is_ok());
}

#[test]
fn an_applied_grant_is_accepted_only_as_it_was_written() {
    let t = T::new();
    cpt::ext::standing(None, &t.config, &t.state).unwrap();
    let applied = "[cpt]\nscopes = [\"company-b\"]\n";
    let sha = cpt::audit::sha256_hex(applied.as_bytes());
    w(&t.config.join("ext/web.toml"), applied);
    let h = cpt::ext::accept_file(None, &t.config, &t.state, "ext/web.toml", &sha, "person:test", "p1").unwrap();
    assert_eq!(h, sha);
    let reg = cpt::store::registered(&t.config, "web").unwrap();
    assert!(cpt::ext::registration_accepted(&t.state, &reg, false).is_ok());
    // Another writer changed it between the write and the accept: not accepted.
    w(&t.config.join("ext/web.toml"), "[cpt]\nscopes = [\"*\"]\nsurface = true\n");
    let e = cpt::ext::accept_file(None, &t.config, &t.state, "ext/web.toml", &sha, "person:test", "p1").unwrap_err();
    assert!(e.contains("not accepted"), "{e}");
    let reg = cpt::store::registered(&t.config, "web").unwrap();
    assert!(cpt::ext::registration_accepted(&t.state, &reg, false).is_err());
}

#[test]
fn the_clients_folder_variables_are_the_ones_cpt_reads() {
    // A program gives cpt other folders by cpt_client::env's names: cpt must read them.
    let t = T::new();
    let a = Cpt::new(env!("CARGO_BIN_EXE_cpt"))
        .apart()
        .in_dir(t.root.join("company-a"))
        .env(cpt_client::env::STATE_DIR, &t.state)
        .env(cpt_client::env::CONFIG_DIR, &t.config)
        .call(&["ext", "files"], "cpt.ext-files/1")
        .unwrap();
    assert_eq!(a.value["config"].as_str().map(PathBuf::from), Some(t.config.clone()), "{}", a.value);
    // ext status keeps its baseline in the state folder.
    Cpt::new(env!("CARGO_BIN_EXE_cpt"))
        .apart()
        .in_dir(t.root.join("company-a"))
        .env(cpt_client::env::STATE_DIR, &t.state)
        .env(cpt_client::env::CONFIG_DIR, &t.config)
        .call(&["ext", "status"], "cpt.ext-status/1")
        .unwrap();
    assert!(t.state.read_dir().unwrap().next().is_some(), "cpt wrote nothing under the state folder it was given");
}

#[test]
fn a_migrate_that_applies_nothing_is_not_a_write_on_the_record() {
    let t = T::new();
    let s = t.cpt().store("workflow", "company-a");
    let steps = [(1, Sql::same("CREATE TABLE x (y TEXT)"))];
    let stored = || cpt::audit::read(&t.root, None, None).unwrap().iter().filter(|r| r["tool"] == "cpt store" && r["op"] == "migrate").count();
    s.migrate(&steps).unwrap();
    assert_eq!(stored(), 1, "the first applies a step: on the record");
    s.migrate(&steps).unwrap();
    s.migrate(&steps).unwrap();
    assert_eq!(stored(), 1, "again, nothing applied: nothing written");
}

#[test]
fn returning_checks_both_changed_and_rows() {
    let t = T::new();
    let s = t.cpt().store("workflow", "company-a");
    s.migrate(&[(1, Sql::same("CREATE TABLE t(x INTEGER)"))]).unwrap();
    let insert = || Statement::new(Sql::same("INSERT INTO t VALUES(7) RETURNING x"));
    let bad = s.tx(&[insert().changed(0).rows(true)]).unwrap();
    assert!(!bad.committed);
    assert!(s.query(Sql::same("SELECT * FROM t"), &[]).unwrap().is_empty());
    let ok = s.tx(&[insert().rows(true).changed(1), Statement::new(Sql::same("SELECT * FROM t")).changed(0)]).unwrap();
    assert!(ok.committed);
    assert_eq!(ok.results[0]["changed"], 1);
    assert_eq!(ok.results[0]["rows"][0]["x"], 7);
}

#[test]
fn a_failed_migration_batch_leaves_no_unrecorded_steps() {
    let t = T::new();
    let s = t.cpt().store("workflow", "company-a");
    let step = Sql::same("CREATE TABLE t(x INTEGER)");
    assert!(s.migrate(&[(1, step.clone()), (2, step.clone())]).is_err());
    assert_eq!(s.migrate(&[(1, step)]).unwrap(), vec![1]);
}

#[test]
fn a_committed_write_recovers_its_audit_and_retries_only_once() {
    let t = T::new();
    let c = t.cpt();
    let store = c.store("workflow", OPERATOR);
    let log = cpt::audit::log_path(&t.root);
    // First use may also record the registration. Fail only the Store delivery.
    store.dialect().unwrap();
    let saved = t.root.join("before-failure");
    let initial = cpt::audit::verify(&t.root).unwrap().lines;
    if log.exists() {
        fs::rename(&log, &saved).unwrap();
    }
    fs::create_dir_all(&log).unwrap();
    let request = json!({"schema":"cpt.store/1","op":"kv.put","scope":OPERATOR,"ext":"workflow","key":"once","value":"private","operation_id":"retry-1"});
    let pending = c.send(&["store"], &request, "cpt.store/1").unwrap();
    assert!(pending.held);
    assert_eq!(pending.value["committed"], true);
    assert_eq!(pending.value["audit_pending"], true);
    assert!(store.get_with_status("once").unwrap().audit_pending);
    assert!(store.put("blocked", &json!(1)).is_err());
    fs::remove_dir(&log).unwrap();
    if saved.exists() {
        fs::rename(&saved, &log).unwrap();
    }
    let replay = c.send(&["store"], &request, "cpt.store/1").unwrap();
    assert!(replay.held && replay.value.get("audit_pending").is_none());
    assert_eq!(store.get("once").unwrap().version, 1);
    assert!(store.clone().operation_id("retry-1").put("once", &json!("changed")).is_err());
    assert!(store.query(Sql::same("SELECT * FROM cpt_receipts"), &[]).is_err());
    let events = cpt::audit::read(&t.root, None, Some(1)).unwrap();
    assert_eq!(events.len(), 1);
    assert!(!events[0].to_string().contains("private"));
    // Simulate termination between log sync and acknowledging delivery.
    let db = rusqlite::Connection::open(t.state.join("store/workflow/operator.sqlite")).unwrap();
    db.execute(
        "INSERT INTO cpt_outbox(tree,id,event,attempted) VALUES(?,?,?,1)",
        rusqlite::params![cpt::store::tree_identity(&t.root).unwrap(), events[0]["delivery_id"].as_str().unwrap(), events[0].to_string()],
    )
    .unwrap();
    assert_eq!(store.get("once").unwrap().version, 1);
    assert_eq!(db.query_row("SELECT count(*) FROM cpt_outbox", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(cpt::audit::verify(&t.root).unwrap().lines, initial + 1);
}

#[test]
fn simultaneous_retries_share_a_receipt_and_one_delivery() {
    let t = T::new();
    let s = t.cpt().store("workflow", "company-a");
    s.dialect().unwrap();
    let callers: Vec<_> = (0..6)
        .map(|_| {
            let scoped = s.clone().operation_id("parallel");
            std::thread::spawn(move || scoped.put("count", &json!(42)))
        })
        .collect();
    for call in callers {
        call.join().unwrap().unwrap();
    }
    assert_eq!(s.get("count").unwrap().version, 1);
    assert_eq!(cpt::audit::read(&t.root, None, None).unwrap().iter().filter(|v| v["event"] == "stored").count(), 1);
}

#[test]
fn local_and_cli_follow_the_same_store_contract() {
    fn check(db: &dyn cpt_client::Db) {
        let step = Sql::same("CREATE TABLE t(x BLOB)");
        assert!(db.migrate(&[(1, step.clone()), (2, step.clone())]).is_err());
        assert_eq!(db.migrate(&[(1, step)]).unwrap(), [1]);
        assert!(db.migrate(&[(1, Sql::same("CREATE TABLE changed(x)"))]).is_err());
        let stmt = || Statement::new(Sql::same("INSERT INTO t VALUES(x'0123') RETURNING x")).rows(true);
        assert!(!db.tx(&[stmt().changed(0)]).unwrap().committed);
        assert!(db.query(Sql::same("SELECT * FROM t"), &[]).unwrap().is_empty());
        let result = db.tx(&[stmt().changed(1)]).unwrap();
        assert!(result.committed);
        assert_eq!(result.results[0]["rows"][0]["x"], json!({"$blob":"0123"}));
        assert!(db.query(Sql::same("DELETE FROM t"), &[]).is_err());
    }
    check(&cpt_client::local::Local::new(&[]));
    let t = T::new();
    check(&t.cpt().store("workflow", "company-a"));
}

#[test]
fn store_recovers_ordered_backlog_only_for_the_current_tree() {
    let t = T::new();
    let c = t.cpt();
    let store = c.store("workflow", OPERATOR);
    store.dialect().unwrap();
    let db = rusqlite::Connection::open(t.state.join("store/workflow/operator.sqlite")).unwrap();
    let tree = cpt::store::tree_identity(&t.root).unwrap();
    let before = cpt::audit::verify(&t.root).unwrap().lines;
    // Persisted cut points either side of marking a delivery attempted.
    for (owner, id, attempted) in [("other", "foreign", 0), (&*tree, "first", 1), (&*tree, "second", 0)] {
        let event = json!({"tool":"cpt store","access":"store","allowed":true,"delivery_id":id});
        db.execute("INSERT INTO cpt_outbox(tree,id,event,attempted) VALUES(?,?,?,?)", rusqlite::params![owner, id, event.to_string(), attempted]).unwrap();
    }
    drop(db);
    for _ in 0..2 {
        t.cpt().store("workflow", OPERATOR).dialect().unwrap();
    }
    let events = cpt::audit::read(&t.root, None, None).unwrap();
    let delivered = events.iter().filter_map(|row| row["delivery_id"].as_str()).collect::<Vec<_>>();
    assert_eq!(delivered, ["first", "second"]);
    assert_eq!(cpt::audit::verify(&t.root).unwrap().lines, before + 2);
    let db = rusqlite::Connection::open(t.state.join("store/workflow/operator.sqlite")).unwrap();
    assert_eq!(db.query_row("SELECT group_concat(id) FROM cpt_outbox", [], |r| r.get::<_, String>(0)).unwrap(), "foreign");
}
