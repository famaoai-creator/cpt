//! The audit log over a long life: sealed segments, a broken end mended, old segments
//! removed, the index rebuilt from what is kept.
use cpt::*;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

fn tree() -> (Tree, PathBuf) {
    let t = Tree::named("work");
    let root = t.root.clone();
    (t, root)
}

fn note(root: &std::path::Path, i: usize) {
    audit::append(root, &json!({ "tool": "test", "access": "note", "i": i })).unwrap();
}

#[test]
fn the_chain_runs_on_across_sealed_segments() {
    let (_t, root) = tree();
    for i in 0..5 {
        note(&root, i);
    }
    let s = index::seal(&root, true).unwrap().expect("sealed");
    assert_eq!((s.first, s.last), (0, 4));
    assert!(audit::segment_path(&root, &s).exists());
    assert!(!audit::log_path(&root).exists() || fs::metadata(audit::log_path(&root)).unwrap().len() == 0);
    for i in 5..8 {
        note(&root, i);
    }
    let v = audit::verify(&root).unwrap();
    assert_eq!((v.lines, v.segments, v.kept), (8, 1, 1));
    assert_eq!(audit::verify_open(&root).unwrap().lines, 8);
    // The first line of the open segment follows the sealed head.
    let open = audit::read(&root, None, None).unwrap();
    assert_eq!(open.len(), 8);
    assert_eq!(open[5]["prev"], json!(s.head));
    assert_eq!(audit::read(&root, None, Some(2)).unwrap().iter().map(|l| l["i"].as_u64().unwrap()).collect::<Vec<_>>(), [6, 7]);
    // A reader that stopped in the sealed segment goes on into the open one.
    let mut out = Vec::new();
    audit::follow_while(&root, Some(4), &mut out, &mut |_| false).unwrap();
    let lines: Vec<serde_json::Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.iter().map(|l| l["line"].as_u64().unwrap()).collect::<Vec<_>>(), [4, 5, 6, 7, 8]);
    assert_eq!(index::load(&root).unwrap().lines(), 8);
}

#[test]
fn a_sealed_segment_changed_is_found() {
    let (_t, root) = tree();
    for i in 0..4 {
        note(&root, i);
    }
    let s = index::seal(&root, true).unwrap().unwrap();
    note(&root, 9);
    let p = audit::segment_path(&root, &s);
    let text = fs::read_to_string(&p).unwrap().replace("\"i\":1", "\"i\":7");
    fs::write(&p, text).unwrap();
    // Same length: only the full check finds it.
    assert!(audit::verify_open(&root).is_ok());
    let e = audit::verify(&root).unwrap_err();
    assert!(e.contains("does not match its seal"), "{e}");
    // Another length: the check before each launch finds it.
    fs::write(&p, "{}\n").unwrap();
    assert!(audit::verify_open(&root).unwrap_err().contains("its seal says"));
}

#[test]
fn a_broken_end_is_mended_and_recorded() {
    let (_t, root) = tree();
    note(&root, 0);
    note(&root, 1);
    // A crash in the middle of a line.
    let log = audit::log_path(&root);
    let mut f = fs::OpenOptions::new().append(true).open(&log).unwrap();
    use std::io::Write;
    f.write_all(b"{\"tool\":\"half").unwrap();
    assert!(audit::verify(&root).unwrap_err().contains("middle of a line"));
    note(&root, 2);
    let v = audit::verify(&root).unwrap();
    assert_eq!(v.lines, 4, "two notes, the recovery, the third note");
    let lines = audit::read(&root, None, None).unwrap();
    assert_eq!(lines[2]["event"], "recovered");
    let kept = std::path::PathBuf::from(lines[2]["kept_as"].as_str().unwrap());
    assert_eq!(fs::read(kept).unwrap(), b"{\"tool\":\"half");
}

#[test]
fn a_line_longer_than_any_tail_still_chains() {
    let (_t, root) = tree();
    let big = "x".repeat(300_000);
    audit::append(&root, &json!({ "tool": "test", "access": "note", "big": big })).unwrap();
    note(&root, 1);
    assert_eq!(audit::verify(&root).unwrap().lines, 2);
}

#[test]
fn removing_old_segments_keeps_what_the_index_knows() {
    let (_t, root) = tree();
    fs::create_dir_all(root.join("b")).unwrap();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\n").unwrap();
    let file = root.join("b/x.md");
    // A tagged write in the first segment.
    audit::append(
        &root,
        &json!({ "tool": "Write", "access": "write", "allowed": true, "path": file, "run": "r1",
        "derived_from": [{ "agreement": "nda-ab", "owner": "company-a" }] }),
    )
    .unwrap();
    let first = index::seal(&root, true).unwrap().unwrap();
    note(&root, 1);
    let second = index::seal(&root, true).unwrap().unwrap();
    note(&root, 2);
    assert!(second.first == first.last + 1);
    // The person removes the first segment (its last line is from today, so: before tomorrow).
    let tomorrow = clock::date(clock::now_unix() + 86_400);
    let gone = audit::prune(&root, &tomorrow, "person:test", &mut |s| index::ensure_checkpoint(&root, s)).unwrap();
    assert_eq!(gone.len(), 2, "both sealed segments end before tomorrow");
    assert!(!audit::segment_path(&root, &first).exists());
    let v = audit::verify(&root).unwrap();
    assert_eq!((v.segments, v.kept), (2, 0));
    assert_eq!(audit::read(&root, None, None).unwrap().last().unwrap()["event"], "pruned");
    // The tag outlives the lines that gave it, also through a rebuild of a lost index.
    let tags = |r: &std::path::Path| origin::of_path(r, &file).unwrap().len();
    assert_eq!(tags(&root), 1);
    for x in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(root.join(format!(".cpt/index.db{x}")));
    }
    index::forget(&root);
    assert_eq!(tags(&root), 1);
    index::rebuild(&root).unwrap();
    assert_eq!(tags(&root), 1);
}

#[test]
fn concurrent_readers_take_each_line_in_once_and_agree() {
    let (_t, root) = tree();
    for i in 0..50 {
        note(&root, i);
    }
    // Many processes' worth of loads at once: one takes the lines in, the rest wait or read.
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let root = root.clone();
            std::thread::spawn(move || {
                for i in 0..20 {
                    note(&root, 100 + i);
                    index::load(&root).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(index::load(&root).unwrap().lines(), 50 + 8 * 20);
    assert!(!index::rebuild(&root).unwrap(), "what the threads took in agrees with the log");
}

#[test]
fn a_seal_cut_short_is_finished_before_anything_follows_it() {
    let (_t, root) = tree();
    for i in 0..4 {
        note(&root, i);
    }
    // Sealed, but stopped before the segment was moved.
    let s = index::seal(&root, true).unwrap().unwrap();
    fs::rename(audit::segment_path(&root, &s), audit::log_path(&root)).unwrap();
    note(&root, 4);
    assert!(audit::segment_path(&root, &s).exists(), "moved before the next line");
    let v = audit::verify(&root).unwrap();
    assert_eq!(v.lines, 5);
    index::forget(&root);
    assert_eq!(index::load(&root).unwrap().lines(), 5, "the index sees the line after the seal");

    // A seal line written halfway: no seal, cut off at the next append.
    for i in 5..7 {
        note(&root, i);
    }
    let sp = s_path(&root);
    let mut text = fs::read_to_string(&sp).unwrap();
    text.push_str("{\"first\":5,\"la");
    fs::write(&sp, text).unwrap();
    assert_eq!(audit::seals(&root).unwrap().len(), 1, "the cut line is no seal");
    note(&root, 7);
    assert!(fs::read_to_string(&sp).unwrap().ends_with('\n'));
    assert_eq!(audit::verify(&root).unwrap().lines, 8);
}

fn s_path(root: &std::path::Path) -> PathBuf {
    root.join(".cpt/audit/seals.jsonl")
}

#[test]
fn a_prune_cut_short_leaves_a_log_that_still_rebuilds() {
    let (_t, root) = tree();
    let mut seals = Vec::new();
    for k in 0..3 {
        for i in 0..3 {
            note(&root, k * 3 + i);
        }
        seals.push(index::seal(&root, true).unwrap().unwrap());
    }
    note(&root, 9);
    // The prune kept its copy at the last segment it meant to remove, removed only the first.
    index::ensure_checkpoint(&root, &seals[1]).unwrap();
    fs::remove_file(audit::segment_path(&root, &seals[0])).unwrap();
    assert!(index::rebuild(&root).is_ok(), "rebuilds from the copy that is there");
    note(&root, 10);
    index::seal(&root, true).unwrap().unwrap();
    index::forget(&root);
    for x in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(root.join(format!(".cpt/index.db{x}")));
    }
    assert!(index::rebuild(&root).is_ok(), "a later seal kept the copy a rebuild needs");
    assert_eq!(index::load(&root).unwrap().lines(), 11);
}

#[test]
fn a_seal_caught_halfway_is_not_taken_for_a_broken_log() {
    // What the check before a launch sees while another launch seals: the seal line is
    // written, the segment not moved yet.
    let (_t, root) = tree();
    for i in 0..4 {
        note(&root, i);
    }
    let s = index::seal(&root, true).unwrap().unwrap();
    fs::rename(audit::segment_path(&root, &s), audit::log_path(&root)).unwrap();
    assert_eq!(audit::verify_open(&root).unwrap().lines, 4);
    assert!(audit::segment_path(&root, &s).exists(), "finished under the log's lock");
    fs::rename(audit::segment_path(&root, &s), audit::log_path(&root)).unwrap();
    assert_eq!(audit::verify(&root).unwrap().lines, 4);
}

#[test]
fn a_line_edited_in_a_seal_caught_halfway_is_still_found() {
    let (_t, root) = tree();
    for i in 0..4 {
        note(&root, i);
    }
    let s = index::seal(&root, true).unwrap().unwrap();
    let open = audit::log_path(&root);
    fs::rename(audit::segment_path(&root, &s), &open).unwrap();
    // Another length: the seal is not finished, and both checks refuse.
    let text = fs::read_to_string(&open).unwrap();
    fs::write(&open, text.replace("\"i\":1", "\"i\":17")).unwrap();
    assert!(audit::verify_open(&root).is_err());
    assert!(audit::verify(&root).is_err());
    assert!(!audit::segment_path(&root, &s).exists());
    // The same length: moved under the lock, then found by the full check.
    fs::write(&open, text.replace("\"i\":1", "\"i\":7")).unwrap();
    let e = audit::verify(&root).unwrap_err();
    assert!(e.contains("does not match its seal"), "{e}");
}

#[test]
fn an_index_from_the_start_refuses_a_sealed_segment_that_does_not_begin_at_its_seal() {
    let (_t, root) = tree();
    for i in 0..4 {
        note(&root, i);
    }
    let s = index::seal(&root, true).unwrap().unwrap();
    let seg = audit::segment_path(&root, &s);
    let text = fs::read_to_string(&seg).unwrap();
    fs::write(&seg, text.split_inclusive('\n').skip(1).collect::<String>()).unwrap();
    for x in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(root.join(format!(".cpt/index.db{x}")));
    }
    // (A load goes on from the copy kept at the seal; a rebuild reads from the start.)
    let e = index::rebuild(&root).unwrap_err();
    assert!(e.contains("cpt audit verify"), "{e}");
    assert!(audit::verify(&root).is_err());
}

#[test]
fn a_prune_keeps_the_judges_settled_records_from_the_lines_it_removes() {
    let (t, root) = tree();
    let state = t.state.clone();
    let judged = |subject: &str| {
        json!({ "tool": "cpt judgment", "access": "judgment", "event": "judged", "compartment": "b",
        "decision": "act", "subject": subject, "judge": "role:checker", "passed": true })
    };
    let decided = |act: &str| json!({ "tool": "cpt act", "access": "act", "event": "executing", "compartment": "b", "act": act, "by": "person:p" });
    // Asked and decided in the segment that goes: settled.
    audit::append(&root, &judged("b:a-1")).unwrap();
    audit::append(&root, &decided("a-1")).unwrap();
    // Asked there, decided only after: its judgment goes with the line.
    audit::append(&root, &judged("b:a-2")).unwrap();
    index::seal(&root, true).unwrap().unwrap();
    let tomorrow = clock::date(clock::now_unix() + 86_400);
    assert_eq!(judgment::prune_log(&root, &state, &tomorrow, "person:test").unwrap().len(), 1);
    audit::append(&root, &decided("a-2")).unwrap();
    let kept = judgment::refresh(&root, &state).unwrap();
    assert_eq!(kept["role:checker"].settled, 1, "{kept:?}");
    assert_eq!(judgment::kept(&state).unwrap()["role:checker"].settled, 1);
}

#[test]
fn follow_waits_for_the_newline_and_checks_the_chain() {
    let (_t, root) = tree();
    note(&root, 1);
    note(&root, 2);
    let path = audit::log_path(&root);
    let log = fs::read_to_string(&path).unwrap();
    fs::write(&path, log.trim_end()).unwrap();
    let mut out = Vec::new();
    audit::follow_while(&root, Some(2), &mut out, &mut |_| false).unwrap();
    assert!(out.is_empty());
    assert_eq!(audit::read(&root, None, None).unwrap().len(), 1);
    fs::write(&path, log.replace("\"i\":2", "\"i\":3")).unwrap();
    assert!(audit::follow_while(&root, Some(2), &mut out, &mut |_| false).is_err());
    assert!(out.is_empty());
}

#[test]
fn a_follower_resumes_only_on_the_expected_history() {
    let (_t, root) = tree();
    note(&root, 1);
    let hash = audit::verify(&root).unwrap().head;
    index::seal(&root, true).unwrap();
    note(&root, 2);
    let mut out = Vec::new();
    assert!(audit::follow_checked(&root, Some(2), Some(audit::genesis()), None, &mut out, &mut |_| false).is_err());
    assert!(out.is_empty());
    audit::follow_checked(&root, Some(2), Some(&hash), None, &mut out, &mut |_| false).unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&out).unwrap()["line"], 2);
}

#[test]
fn multi_megabyte_rows_and_a_torn_utf8_suffix_are_handled_once() {
    let (_t, root) = tree();
    let start = std::time::Instant::now();
    audit::append(&root, &json!({"big":"x".repeat(8<<20)})).unwrap();
    let append = std::time::Instant::now();
    note(&root, 1);
    eprintln!("8 MiB log entry: {:?}, following append: {:?}", append - start, append.elapsed());
    use std::io::Write;
    fs::OpenOptions::new().append(true).open(audit::log_path(&root)).unwrap().write_all(&[0xe3, 0x81]).unwrap();
    assert_eq!(index::load(&root).unwrap().lines(), 2);
    assert_eq!(audit::read(&root, None, None).unwrap().len(), 2);
    note(&root, 2);
    assert_eq!(audit::verify(&root).unwrap().lines, 4);
}

#[test]
fn a_running_follower_keeps_its_position_when_the_segment_rotates() {
    let (_t, root) = tree();
    note(&root, 1);
    let mut out = Vec::new();
    let mut polls = 0;
    audit::follow_while(&root, Some(1), &mut out, &mut |printed| {
        polls += 1;
        if polls == 1 {
            assert_eq!(printed, 1);
            index::seal(&root, true).unwrap();
            note(&root, 2);
            true
        } else {
            false
        }
    })
    .unwrap();
    let lines: Vec<_> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["line"].clone()).collect();
    assert_eq!(lines, vec![json!(1), json!(2)]);
}

#[test]
fn contended_writers_and_sealing_keep_each_record_once() {
    let (_t, root) = tree();
    note(&root, 0);
    let ready = std::sync::Barrier::new(17);
    std::thread::scope(|scope| {
        let write = |worker: usize| {
            ready.wait();
            for i in 1..=4 {
                note(&root, worker * 4 + i);
            }
        };
        for worker in 0..16 {
            scope.spawn(move || write(worker));
        }
        ready.wait();
        index::seal(&root, true).unwrap().expect("initial record to seal");
    });
    assert_eq!(audit::verify(&root).unwrap().lines, 65);
    let mut ids: Vec<_> = audit::read(&root, None, None).unwrap().into_iter().map(|line| line["i"].as_u64().unwrap()).collect();
    ids.sort_unstable();
    assert_eq!(ids, (0..65).collect::<Vec<_>>());
}

/// `cpt autonomy tick` refreshes the judges' records every round: it reads the log on from
/// where the last refresh stopped, and from the start again whenever what it kept is not of
/// the log and the files it finds (another history, a pruned log, a file removed or changed).
#[test]
fn a_refresh_reads_on_from_the_last_one_only_on_the_history_it_read() {
    let (t, root) = tree();
    let state = t.state.clone();
    let judged = |subject: &str| {
        json!({ "tool": "cpt judgment", "access": "judgment", "event": "judged", "compartment": "b",
        "decision": "act", "subject": subject, "judge": "role:checker", "passed": true })
    };
    let decided = |act: &str, word: &str| json!({ "tool": "cpt act", "access": "act", "event": word, "compartment": "b", "act": act, "by": "person:p" });
    let read = || -> serde_json::Value { serde_json::from_slice(&fs::read(state.join("judgment/read.json")).unwrap()).unwrap() };
    let checker = |s: &std::collections::BTreeMap<String, judgment::Stat>| (s["role:checker"].judged, s["role:checker"].settled, s["role:checker"].agreed);
    let same_as_the_log = |kept: &std::collections::BTreeMap<String, judgment::Stat>| assert_eq!(json!(kept), json!(judgment::stats(&root).unwrap()));

    audit::append(&root, &judged("b:a-1")).unwrap();
    audit::append(&root, &judged("b:a-2")).unwrap();
    let first = judgment::refresh(&root, &state).unwrap();
    assert_eq!(checker(&first), (2, 0, 0));
    assert_eq!(read()["next"], 2);

    // Decided after the refresh: the judgment it kept open is settled by the lines read on.
    audit::append(&root, &decided("a-1", "executing")).unwrap();
    audit::append(&root, &judged("b:a-3")).unwrap();
    let second = judgment::refresh(&root, &state).unwrap();
    assert_eq!(checker(&second), (3, 1, 1));
    assert_eq!(read()["next"], 4);
    same_as_the_log(&second);
    // Nothing new: the same again.
    assert_eq!(json!(judgment::refresh(&root, &state).unwrap()), json!(second));

    // A kept file removed (as its error says a person may): everything is read again.
    fs::remove_file(state.join("judgment/settled.json")).unwrap();
    audit::append(&root, &decided("a-2", "withdrawn")).unwrap();
    let third = judgment::refresh(&root, &state).unwrap();
    assert_eq!(checker(&third), (3, 2, 1), "a-1 is settled again from the log, not lost with the file");
    same_as_the_log(&third);

    // What was kept does not read, or names a line the log does not have: from the start.
    fs::write(state.join("judgment/read.json"), "{").unwrap();
    assert_eq!(json!(judgment::refresh(&root, &state).unwrap()), json!(third));
    let mut r = read();
    r["head"] = json!("0".repeat(64));
    fs::write(state.join("judgment/read.json"), r.to_string()).unwrap();
    audit::append(&root, &decided("a-3", "executing")).unwrap();
    let fourth = judgment::refresh(&root, &state).unwrap();
    assert_eq!(checker(&fourth), (3, 3, 2));
    same_as_the_log(&fourth);

    // Across a seal the reading goes on; a prune takes the judgments of its lines with it.
    audit::append(&root, &judged("b:a-4")).unwrap();
    index::seal(&root, true).unwrap().unwrap();
    audit::append(&root, &judged("b:a-5")).unwrap();
    let fifth = judgment::refresh(&root, &state).unwrap();
    assert_eq!(checker(&fifth), (5, 3, 2));
    same_as_the_log(&fifth);
    let tomorrow = clock::date(clock::now_unix() + 86_400);
    assert_eq!(judgment::prune_log(&root, &state, &tomorrow, "person:test").unwrap().len(), 1);
    audit::append(&root, &decided("a-4", "executing")).unwrap();
    audit::append(&root, &decided("a-5", "executing")).unwrap();
    let sixth = judgment::refresh(&root, &state).unwrap();
    assert_eq!(checker(&sixth), (1, 4, 3), "a-4 was asked in the lines removed and decided after: it goes with them, as before");
}
