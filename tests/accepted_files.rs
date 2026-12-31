//! What runs without the person at a terminal uses the operator's files only as the person
//! accepted them (`cpt ext accept`), whichever command starts what they declare.
use std::fs;
use std::process::Output;

#[path = "support/tree.rs"]
mod support;
use support::day;
#[path = "support/backup.rs"]
mod fixture;
use fixture::{NDA, T};

fn cpt(t: &T, args: &[&str]) -> Output {
    support::cpt().args(args).current_dir(&t.root).env("CPT_CONFIG_DIR", &t.config).env("CPT_STATE_DIR", &t.state).output().unwrap()
}

fn accept(t: &T) {
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:me").unwrap();
}

/// The person accepted what is there; then `kit-indexes.toml` declares the folder worker
/// over a folder that holds no kit.
fn index_not_accepted() -> T {
    let t = T::new("", "");
    fs::create_dir_all(&t.config).unwrap();
    accept(&t);
    let exe = support::package_exe("cpt-kit-index-folder");
    let sha = cpt::runtime::sha256_file(&exe).unwrap();
    let kits = t.base.join("index");
    fs::create_dir_all(kits.join("kits")).unwrap();
    let env = format!("env = {{ CPT_INDEX_DIR = {:?} }}", kits.display().to_string());
    let command = exe.display().to_string();
    support::write(&t.config, cpt::kit::index::CONFIG_FILE, &format!("[index.x]\ncommand = [{command:?}]\nsha256 = \"{sha}\"\n{env}\n"));
    t
}

#[test]
fn a_program_runs_an_index_worker_only_once_the_person_accepted_the_file_that_declares_it() {
    let t = index_not_accepted();
    let o = cpt(&t, &["kit", "search", "x", ""]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && o.stdout.is_empty(), "{o:?}");
    assert!(err.contains("kit-indexes.toml (new)") && err.contains("cpt ext accept"), "{err}");

    accept(&t);
    let o = cpt(&t, &["kit", "search", "x", ""]);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("\"candidates\""), "{o:?}");
}

#[test]
fn every_command_that_may_start_what_the_files_declare_is_refused_to_a_program_until_they_are_accepted() {
    let t = index_not_accepted();
    let commands: &[&[&str]] = &[
        &["autonomy", "tick"],
        &["matter", "tick"],
        &["matter", "move", "company-a/m1", "--to", "done"],
        &["fact", "record", "company-a/m1", "--name", "f", "--value", "{}"],
        &["act", "request", "company-a", "--tool", "x:y"],
        &["act", "read", "company-a", "--tool", "x:y"],
        &["act", "deliver", "company-a/x1"],
        &["backup", "pack", "company-a", "nas"],
        &["backup", "audit", "nas"],
        &["kit", "search", "x", ""],
        &["kit", "fetch", "x", "notes@1"],
        &["queue", "post"],
    ];
    let waits = "the operator's files changed since the person accepted them";
    for args in commands {
        let o = cpt(&t, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains(waits), "cpt {}: {err}", args.join(" "));
    }
    // What starts nothing of theirs still answers.
    for args in [&["matter", "list"][..], &["act", "list"], &["kit", "list"], &["backup", "list"], &["queue"]] {
        let o = cpt(&t, args);
        assert!(o.status.success(), "cpt {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr));
    }
    // Once accepted, none is refused for that.
    accept(&t);
    for args in commands {
        let err = String::from_utf8_lossy(&cpt(&t, args).stderr).into_owned();
        assert!(!err.contains(waits), "cpt {}: {err}", args.join(" "));
    }
}

#[test]
fn a_disposal_deletes_here_while_the_files_wait_and_leaves_the_workers_part_to_the_next() {
    let t = T::new("put = \"second\"\n[backup.nas.claims]\nnda-ba = \"NDA 5\"\n", "");
    let second = t.second("");
    t.answer_from_b();
    let g = t.pack();
    accept(&t);
    support::write(&t.config, "autonomy.toml", "owner = \"P\"\n[[rule]]\ndecision = \"dispose\"\nmode = \"live\"\n");
    t.terms(&format!("until = \"{}\"\n", day(-1)));
    t.second("timeout_secs = 60\n");
    let part = second.join(&g.id).join("agreements/nda-ba");

    let o = cpt(&t, &["agreement", "dispose", NDA]);
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success(), "{out} {err}");
    assert!(!t.root.join("a/work/answer.md").exists(), "what is here is deleted");
    assert!(part.exists() && out.contains("cpt ext accept"), "the worker was not run, and why is said: {out}");

    accept(&t);
    let o = cpt(&t, &["agreement", "dispose", NDA]);
    assert!(o.status.success(), "{o:?}");
    assert!(!part.exists(), "the next disposal reaches it");
}
