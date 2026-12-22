//! Run the same assertions for each backend against a fresh store.
use cpt::store::{self, Backend, Expect};

fn conforms(open: impl Fn(&str, &str) -> Box<dyn Backend> + Sync) {
    let mut db = open("one", "a");
    let migration = [(1, "CREATE TABLE tickets(id INTEGER PRIMARY KEY)".to_string())];
    db.migrate(&migration).unwrap();
    assert_eq!(db.migrate(&migration).unwrap()["applied"], serde_json::json!([]));
    assert!(db.migrate(&[(1, "CREATE TABLE changed(id INTEGER)".into())]).is_err());
    for (ext, scope) in [("one", "b"), ("two", "a"), ("one", "operator")] {
        let mut other = open(ext, scope);
        assert!(other.query("SELECT * FROM tickets", &[]).is_err());
        other.migrate(&migration).unwrap();
    }
    assert!(db.query("INSERT INTO tickets VALUES(1)", &[]).is_err());
    assert!(db.query("SELECT * FROM cpt_migrations", &[]).is_err());
    for sql in ["DELETE FROM cpt_migrations", "BEGIN", "COMMIT"] {
        assert!(db.tx(&[(sql.into(), vec![], None)], false).is_err(), "{sql}");
    }
    let once = Some(Expect { changed: Some(1), rows: None });
    let insert = ("INSERT INTO tickets VALUES(1)".into(), vec![], once.clone());
    let consume = ("DELETE FROM tickets WHERE id=1".into(), vec![], once);
    assert_eq!(db.tx(&[insert.clone(), consume.clone(), consume.clone()], false).unwrap()["committed"], false);
    assert_eq!(db.query("SELECT * FROM tickets", &[]).unwrap()["rows"], serde_json::json!([]));
    assert_eq!(db.tx(&[insert], false).unwrap()["committed"], true);
    drop(db);
    let race = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let spend = || {
            race.wait();
            let mut again = open("one", "a");
            again.tx(std::slice::from_ref(&consume), false).unwrap()["committed"].as_bool().unwrap()
        };
        let other = scope.spawn(spend);
        assert_ne!(spend(), other.join().unwrap());
    });
    assert_eq!(open("one", "a").tx(&[consume], false).unwrap()["committed"], false);
}

#[test]
fn sqlite_obeys_store_contract() {
    let temp = tempfile::tempdir().unwrap();
    conforms(|ext, scope| store::open(temp.path(), temp.path(), ext, scope).unwrap());
}

#[test]
fn an_unavailable_backend_never_falls_back_to_sqlite() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("store.toml"), "backend='postgres'").unwrap();
    assert!(store::open(temp.path(), temp.path(), "one", "a").is_err());
    assert!(!temp.path().join("store").exists());
}
