//! Retry an operator notification after a transient queue failure.
use std::fs;
#[path = "support/tree.rs"]
mod tree;

#[test]
fn a_failed_queue_write_does_not_advance_the_audit_cursor() {
    let t = tree::Tree::new();
    t.label("ops", "ops", "");
    tree::w(&t.config.join("doubtful.toml"), "[[pattern]]\nname='notice'\nwhen={ event='demo' }\n");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let tick = || cpt::doubtful::tick(&t.root, &t.config, &t.state);
    tick().unwrap();
    cpt::audit::append(&t.root, &serde_json::json!({"event":"demo","compartment":"ops","tool":"test"})).unwrap();
    let file = t.state.join("queue/queue.json");
    tree::w(&file, "incomplete");
    assert!(tick().is_err());
    fs::remove_file(file).unwrap();
    assert_eq!(tick().unwrap().len(), 1, "retry should enqueue the notice");
    assert!(tick().unwrap().is_empty());
}
