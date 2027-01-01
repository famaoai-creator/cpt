use cpt::*;
use std::fs;

#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

#[test]
fn one_scan_discovers_deep_and_hidden_compartments_and_reports_broken_labels_the_same_way() {
    let t = Tree::new();
    t.label("plain", "plain", "");
    t.label(".hidden/valid", "hidden-valid", "");
    t.label("deep/d2/d3/d4/d5/d6/d7", "deep-valid", "");
    t.write("bad/.label.toml", "not toml [");
    t.write("six/s2/s3/s4/s5/s6/.label.toml", "not toml [");
    t.write("seven/s2/s3/s4/s5/s6/s7/.label.toml", "not toml [");
    t.write(".hidden/bad/.label.toml", "not toml [");

    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    let ids: Vec<String> = scan.dirs().map(|(id, _)| id.to_string()).collect();
    assert_eq!(ids, ["deep-valid", "hidden-valid", "plain"], "valid labels are compartments wherever discovery reaches them");
    assert_eq!(scan.len(), 3);

    let broken = intake::broken_labels(&t.root);
    assert_eq!(scan.broken_labels(), broken.as_slice());
    let folders: Vec<&str> = broken.iter().map(|(folder, _)| folder.as_str()).collect();
    assert_eq!(folders, ["bad", "six/s2/s3/s4/s5/s6"], "the operator-facing report keeps its depth and dot-folder limits");

    t.label("bad", "fixed", "");
    let now: Vec<String> = scan.broken_labels_now(&t.root).into_iter().map(|(folder, _)| folder).collect();
    assert_eq!(now, ["six/s2/s3/s4/s5/s6"], "a label fixed during a long tick is not reported from stale scan evidence");
}

#[cfg(unix)]
#[test]
fn a_compartment_folder_replaced_by_a_symlink_is_not_used_from_a_scan() {
    let t = Tree::new();
    t.label("a", "company-a", "");
    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    let id = CompartmentId::new("company-a").unwrap();
    assert!(scan.dir(&id).is_some());

    fs::remove_dir_all(t.root.join("a")).unwrap();
    t.label("replacement", "company-a", "");
    std::os::unix::fs::symlink(t.root.join("replacement"), t.root.join("a")).unwrap();

    assert!(scan.dir(&id).is_none(), "a fresh walk would not follow the link");
    assert!(scan.dirs().next().is_none(), "nor would it list the compartment");
    assert!(intake::compartment_from_scan(&scan, &id).is_err());
}

#[test]
fn a_scan_finds_folders_but_compartment_labels_are_read_again_before_use() {
    let t = Tree::new();
    t.label("a", "company-a", "");
    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    assert_eq!(intake::compartments_from_scan(&scan).len(), 1);

    fs::write(t.root.join("a/.label.toml"), "compartment = \"company-a\"\nstatus = \"closed\"\n").unwrap();
    assert!(intake::compartments_from_scan(&scan).is_empty(), "closed after the walk: not active");
    let err = match intake::active_compartment_from_scan(&scan, &CompartmentId::new("company-a").unwrap()) {
        Ok(_) => panic!("a closed compartment is not active"),
        Err(err) => err,
    };
    assert!(err.contains("not active"), "{err}");

    fs::write(t.root.join("a/.label.toml"), "compartment = \"company-b\"\n").unwrap();
    let err = match intake::compartment_from_scan(&scan, &CompartmentId::new("company-a").unwrap()) {
        Ok(_) => panic!("a relabeled folder is not the compartment the scan found"),
        Err(err) => err,
    };
    assert!(err.contains("company-b"), "{err}");
}

#[test]
fn expiry_does_not_close_from_a_scan_folder_whose_label_now_names_another_compartment() {
    let t = Tree::new();
    t.label("a", "company-a", "until = \"2020-01-01\"\ngrace = \"1d\"\nend = \"close\"\n");
    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    fs::write(t.root.join("a/.label.toml"), "compartment = \"company-b\"\nuntil = \"2020-01-01\"\ngrace = \"1d\"\nend = \"close\"\n").unwrap();

    let state = tempfile::tempdir().unwrap();
    let calls = std::cell::Cell::new(0);
    let close = |_: &CompartmentId, _: &Label| {
        calls.set(calls.get() + 1);
        Ok(serde_json::json!({ "closed": true }))
    };
    let out = expiry::tick_in(&t.root, state.path(), "2020-01-03", clock::now_unix(), &close, &scan).unwrap();
    assert_eq!(calls.get(), 0, "a relabeled folder is not company-a's label");
    assert!(out.is_empty(), "{out:?}");

    fs::write(t.root.join("a/.label.toml"), "compartment = \"company-a\"\nuntil = \"2020-01-01\"\ngrace = \"1d\"\nend = \"close\"\n").unwrap();
    let out = expiry::tick_in(&t.root, state.path(), "2020-01-03", clock::now_unix(), &close, &scan).unwrap();
    assert_eq!(calls.get(), 1, "the same folder is used again when its label is company-a");
    assert!(!out.is_empty());
}

/// A scout's wrong cadence does not hide its compartment, and still stops what reads the
/// whole label (its backups, say): the scan tells of it as `intake::broken_labels` does.
#[test]
fn a_label_wrong_only_in_its_scout_cadence_is_a_compartment_and_is_told_as_broken() {
    let t = Tree::new();
    let scout = "[role.scout]\nwrite = []\nshell = false\nconnections = []\n[intake.ideas]\nkind = \"drop\"\n\
                 [scout]\nrole = \"scout\"\ninto = \"ideas\"\nevery = \"nonsense\"\n";
    t.label("a", "company-a", scout);
    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    assert_eq!(scan.len(), 1, "it is found");
    let broken = intake::broken_labels(&t.root);
    assert!(broken.len() == 1 && broken[0].1.contains("every"), "{broken:?}");
    assert_eq!(scan.broken_labels(), broken.as_slice());
    assert_eq!(scan.broken_labels_now(&t.root), broken);

    fs::remove_dir_all(t.root.join("a")).unwrap();
    assert!(scan.broken_labels_now(&t.root).is_empty(), "a folder removed since is not told as broken");
}

/// The folder above a compartment replaced by a link into another managed tree: a fresh walk
/// finds nothing there, so neither does a list made before.
#[cfg(unix)]
#[test]
fn a_compartment_whose_parent_folder_became_a_symlink_is_not_used_from_an_earlier_list() {
    let (t, other) = (Tree::new(), Tree::named("other"));
    t.label("clients/a", "company-a", "");
    other.label("clients/a", "company-a", "");
    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    let found = intake::compartments_from_scan(&scan);
    assert_eq!(intake::active_now(&t.root, &found).len(), 1);

    fs::rename(t.root.join("clients"), t.base.join("moved")).unwrap();
    std::os::unix::fs::symlink(other.root.join("clients"), t.root.join("clients")).unwrap();
    assert!(intake::compartments(&t.root).unwrap().is_empty(), "a fresh walk does not follow the link");
    assert!(intake::active_now(&t.root, &found).is_empty());
    let id = CompartmentId::new("company-a").unwrap();
    assert!(channel::channel_of_in(&t.root, &found, &id, "any").unwrap_err().contains("symlink"));
}

/// What waits in a compartment the tick's walk does not have (made, moved or repaired since)
/// stays open; what waited in one that is gone ends, as with a walk of its own.
#[test]
fn a_sync_with_an_earlier_scan_does_not_end_what_waits_in_a_compartment_made_since() {
    use queue::State;
    let t = Tree::new();
    t.label("a", "company-a", "");
    let scan = run::CompartmentScan::scan(&t.root).unwrap();
    let found = intake::compartments_from_scan(&scan);

    t.label("b", "company-b", "[keep]\nqueue = \"365d\"\n");
    let b = CompartmentId::new("company-b").unwrap();
    let place = work::Place { root: t.root.clone(), dir: t.root.join("b"), compartment: b.clone() };
    let id = work::open(&place, "work", vec![work::Criterion::Ask("ready?".into())], "person:t").unwrap();
    work::deliver(&place, &id, "", "person:t").unwrap();
    let q = queue::sync(&t.root, &t.state, 10).unwrap().pop().unwrap();
    // A note of cpt's own whose cause stands in company-b's ledger: an envelope's outcome.
    tree::write(&t.state, "send/company-b.json", r#"{ "e1": { "status": "sending", "at": 10 } }"#);
    let note = queue::inform_once(&t.root, &t.state, &b, "send-unknown:company-b:e1", "not known", 10).unwrap().unwrap();
    let sync = |now| queue::sync_in(&t.root, &t.state, now, &found, &scan).unwrap();
    let state = |id: &str| queue::get(&t.state, id).unwrap().state;

    sync(11);
    assert_eq!(state(&q.id), State::Open, "the earlier walk does not have company-b: that decides nothing");
    assert_eq!(state(&note), State::Open, "its cause stands");

    // Answered long ago, kept by the label of a compartment the walk does not have.
    queue::decided_elsewhere(&t.root, &t.state, &q.subject, "rework", "person:t", 12).unwrap();
    work::verdict(&place, &id, work::Verdict::Rework, "again", "person:t").unwrap();
    sync(12 + 100 * 86_400);
    assert_eq!(state(&q.id), State::Closed, "kept for the 365 days its label says");

    // Gone: what waits there ends.
    let id = work::open(&place, "more", vec![work::Criterion::Ask("ready?".into())], "person:t").unwrap();
    work::deliver(&place, &id, "", "person:t").unwrap();
    let now = 13 + 100 * 86_400;
    let q = queue::sync(&t.root, &t.state, now).unwrap().into_iter().find(|q| q.state == State::Open).unwrap();
    fs::remove_dir_all(t.root.join("b")).unwrap();
    sync(now + 1);
    assert_eq!(state(&q.id), State::Closed);
    assert_eq!(state(&note), State::Closed);
}
