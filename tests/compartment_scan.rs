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
    assert_eq!(intake::compartments_from_scan(&scan).unwrap().len(), 1);

    fs::write(t.root.join("a/.label.toml"), "compartment = \"company-a\"\nstatus = \"closed\"\n").unwrap();
    assert!(intake::compartments_from_scan(&scan).unwrap().is_empty(), "closed after the walk: not active");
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
