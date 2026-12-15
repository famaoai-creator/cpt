//! A compartment's label is read up to 1 MiB (`cpt::label::MAX_LABEL_BYTES`). A longer one
//! is an error wherever it is read, never a label passed over as if it said nothing.

use std::fs;

#[path = "support/tree.rs"]
mod support;
use support::{day, Tree};

const MIB: usize = 1 << 20;

/// A label of exactly `len` bytes for compartment `c`, padded with a comment.
fn label_of_len(c: &str, rest: &str, len: usize) -> String {
    let head = format!("compartment = \"{c}\"\n{rest}#");
    format!("{head}{}\n", "x".repeat(len - head.len() - 1))
}

#[test]
fn a_label_up_to_the_limit_is_read_and_a_longer_one_is_an_error() {
    let t = Tree::new();
    t.write("a/.label.toml", &label_of_len("a", "", MIB));
    let dir = t.root.join("a");
    assert_eq!(cpt::label::read(&dir).unwrap().compartment.as_str(), "a");
    t.write("a/.label.toml", &label_of_len("a", "", MIB + 1));
    let e = cpt::label::read_text(&dir).unwrap_err();
    assert!(cpt::label::too_large(&e), "{e}");
    assert!(e.to_string().contains("larger than 1 MiB"), "{e}");
    let e = cpt::label::read(&dir).unwrap_err();
    assert!(e.contains(".label.toml: larger than 1 MiB"), "{e}");
    // A session there is refused, not let in without its label.
    let a = cpt::CompartmentId::new("a").unwrap();
    assert!(!cpt::access::session_open(&t.root, &a, &day(0)).unwrap_or(false));
    t.write("a/notes.md", "n");
    let read = cpt::access::judge(Some(&a), cpt::Access::Read, &dir.join("notes.md"), &t.root);
    assert!(read.is_err() || read.is_ok_and(|(_, d)| !d.allowed), "a file under a label cpt did not read is not let in");
}

#[test]
fn a_label_longer_than_the_limit_is_not_written() {
    let t = Tree::new();
    t.label("a", "a", "");
    let e = cpt::label::check(&t.root, "a", &label_of_len("a", "", MIB + 1), &|_| true).unwrap_err();
    assert!(e.to_string().contains("a label is at most 1 MiB: shorten it"), "{e}");
    assert!(cpt::label::check(&t.root, "a", &label_of_len("a", "", MIB), &|_| true).is_ok());
}

/// A label cpt cannot read makes no compartment (as one that does not parse): nothing inside
/// it is let in, and the tick names it every time rather than passing it over.
#[test]
fn the_tick_names_a_label_too_long_to_read() {
    let t = Tree::new();
    let outside = t.base.join("nas");
    fs::create_dir_all(&outside).unwrap();
    let backup = format!("until = \"{}\"\n[backup.nas]\npath = '{}'\nevery = \"1d\"\n", day(-1), outside.display());
    t.write("a/.label.toml", &label_of_len("a", &backup, MIB + 1));
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"backup\"\ncompartment = \"a\"\n").unwrap();
    let out = t.cpt("").args(["autonomy", "tick"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let named = v["matters"].as_array().unwrap().iter().any(|m| m["label_error"].as_str().is_some_and(|e| e.contains("larger than 1 MiB")));
    assert!(named, "{v}");
    assert!(fs::read_dir(&outside).unwrap().next().is_none(), "no backup was made from a label cpt did not read");
}
