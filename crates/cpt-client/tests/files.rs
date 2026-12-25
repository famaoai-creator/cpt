//! `cpt_client::files` and the folders of `cpt_client::env`.

use cpt_client::{env, files};
use std::path::PathBuf;

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cpt-client-files-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_replaced_file_is_whole_and_leaves_no_temporary_file() {
    let d = scratch("whole");
    let p = d.join("a.toml");
    files::replace(&p, b"one").unwrap();
    files::replace(&p, b"two").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"two");
    let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["a.toml"], "only the file itself is left");
    // No folder to write in: an error, and nothing made.
    assert!(files::replace(&d.join("missing").join("b"), b"x").is_err());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_created_file_is_not_clobbered() {
    let d = scratch("create");
    let p = d.join("once.json");
    files::create_new(&p, b"first").unwrap();
    let e = files::create_new(&p, b"second").unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&p).unwrap(), b"first");
    let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["once.json"], "only the file itself is left");
    std::fs::remove_dir_all(&d).unwrap();
}

// Unix: Windows may refuse a rename over a file another rename is replacing at that moment.
#[cfg(unix)]
#[test]
fn two_writes_of_one_file_at_once_leave_one_whole_text_never_a_mix() {
    let d = scratch("race");
    let p = d.join("console.toml");
    let texts: Vec<String> = ["a", "b"].iter().map(|c| format!("x = \"{}\"\n", c.repeat(200_000))).collect();
    files::replace(&p, texts[0].as_bytes()).unwrap();
    std::thread::scope(|s| {
        for t in &texts {
            let p = &p;
            s.spawn(move || {
                for _ in 0..20 {
                    files::replace(p, t.as_bytes()).unwrap();
                }
            });
        }
        // Whoever reads meanwhile reads one whole text.
        for _ in 0..200 {
            let now = std::fs::read_to_string(&p).unwrap();
            assert!(texts.contains(&now), "a half-written or mixed file ({} bytes)", now.len());
        }
    });
    let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 1, "no temporary file stays: {left:?}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[cfg(unix)]
#[test]
fn a_private_file_is_its_owners_only() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("private");
    let p = d.join("s");
    files::replace_private(&p, b"k").unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    std::fs::remove_dir_all(&d).unwrap();
}

fn lock_file(p: &std::path::Path) -> std::fs::File {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(p).unwrap()
}

#[test]
fn a_lock_is_one_holders_until_its_guard_is_dropped() {
    let d = scratch("lock");
    let p = d.join("a.lock");
    let held = files::Locked::take(lock_file(&p)).unwrap().expect("free");
    assert!(files::Locked::take(lock_file(&p)).unwrap().is_none(), "held");
    let err = files::Locked::wait_for(lock_file(&p), std::time::Duration::from_millis(5)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    assert!(files::Locked::take(lock_file(&p)).unwrap().is_none());
    drop(held);
    let waited = files::Locked::wait(lock_file(&p)).unwrap();
    assert!(files::Locked::take(lock_file(&p)).unwrap().is_none(), "held by the one that waited");
    drop(waited);
    assert!(files::Locked::take(lock_file(&p)).unwrap().is_some());
    std::fs::remove_dir_all(&d).unwrap();
}

/// A program that another thread is starting has a copy of the lock's open file until it
/// execs, and the OS keeps a file lock as long as any copy is open: the lock is free when its
/// holder lets go, not when that copy closes.
#[cfg(unix)]
#[test]
fn a_program_being_started_does_not_keep_a_lock_held() {
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    let d = scratch("starting");
    let p = d.join("a.lock");
    let held = files::Locked::take(lock_file(&p)).unwrap().expect("free");
    let (mut forked, mut says_forked) = std::io::pipe().unwrap();
    let (mut may_exec, mut go) = std::io::pipe().unwrap();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", ":"]);
    // SAFETY: between fork and exec the child only writes one byte and reads one byte.
    unsafe {
        cmd.pre_exec(move || {
            says_forked.write_all(b"1")?;
            may_exec.read_exact(&mut [0u8])
        });
    }
    let starting = std::thread::spawn(move || cmd.status());
    // The child is forked (it has its copy of the lock's file) and has not exec'd.
    forked.read_exact(&mut [0u8]).unwrap();
    let while_held = files::Locked::take(lock_file(&p)).unwrap().is_none();
    drop(held);
    let after = files::Locked::take(lock_file(&p)).unwrap().is_some();
    go.write_all(b"1").unwrap();
    assert!(starting.join().unwrap().unwrap().success());
    assert!(while_held, "its holder has it");
    assert!(after, "let go");
    std::fs::remove_dir_all(&d).unwrap();
}

// The one test that sets the process's environment (tests of a file run on threads).
#[test]
fn the_folders_follow_the_environment_then_the_home() {
    std::env::set_var("HOME", "/h");
    std::env::set_var("CPT_CONFIG_DIR", "/c");
    std::env::remove_var("CPT_STATE_DIR");
    assert_eq!(env::home(), Some(PathBuf::from("/h")));
    assert_eq!(env::config_dir(), Some(PathBuf::from("/c")));
    assert_eq!(env::state_dir(), Some(PathBuf::from("/h/.local/state/cpt")));
    // An empty value is none.
    std::env::set_var("CPT_CONFIG_DIR", "");
    assert_eq!(env::config_dir(), Some(PathBuf::from("/h/.config/cpt")));
    std::env::set_var("HOME", "");
    std::env::set_var("USERPROFILE", "/w");
    assert_eq!(env::home(), Some(PathBuf::from("/w")), "Windows' home when HOME is empty or unset");
    std::env::remove_var("USERPROFILE");
    assert_eq!((env::home(), env::state_dir()), (None, None));
}

#[test]
fn a_folder_is_copied_whole_or_the_copy_fails() {
    let d = scratch("tree");
    let from = d.join("from");
    std::fs::create_dir_all(from.join("a/b")).unwrap();
    std::fs::write(from.join("top.txt"), b"1").unwrap();
    std::fs::write(from.join("a/b/deep.txt"), b"2").unwrap();
    files::copy_tree(&from, &d.join("to")).unwrap();
    assert_eq!(std::fs::read(d.join("to/top.txt")).unwrap(), b"1");
    assert_eq!(std::fs::read(d.join("to/a/b/deep.txt")).unwrap(), b"2");
    assert!(files::copy_tree(&d.join("missing"), &d.join("to2")).is_err());
    // A link is not followed and not dropped: the copy fails and names it.
    #[cfg(unix)]
    {
        std::fs::write(d.join("outside.txt"), b"secret").unwrap();
        std::os::unix::fs::symlink(d.join("outside.txt"), from.join("a/link.txt")).unwrap();
        let e = files::copy_tree(&from, &d.join("to3")).unwrap_err();
        assert!(e.to_string().contains("link.txt") && e.to_string().contains("a link"), "{e}");
        assert!(!d.join("to3/a/link.txt").exists());
        std::fs::remove_file(from.join("a/link.txt")).unwrap();
        std::os::unix::fs::symlink(d.join("missing"), from.join("dangling")).unwrap();
        assert!(files::copy_tree(&from, &d.join("to4")).is_err());
        std::fs::remove_file(from.join("dangling")).unwrap();
    }
    // Deeper than the bound.
    let mut deep = from.clone();
    for _ in 0..=files::MAX_TREE_DEPTH {
        deep.push("d");
    }
    std::fs::create_dir_all(&deep).unwrap();
    let e = files::copy_tree(&from, &d.join("to5")).unwrap_err();
    assert!(e.to_string().contains("nested deeper"), "{e}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn only_plain_relative_paths_are_joined() {
    for good in ["company-a-20261211-b1", "agreements/nda-ab", "3", "a.b/c_d"] {
        assert!(files::plain_relative(good).is_ok(), "{good}");
    }
    for bad in ["", ".", "..", "../x", "a/../b", "/etc", "./a", "a/./b", "a//b", "a/", "a\\b", "a\nb", "a\u{1b}b"] {
        assert!(files::plain_relative(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn an_io_error_becomes_a_sentence_with_the_verb_and_the_path() {
    let d = scratch("failed");
    let missing = d.join("none.toml");
    let e = std::fs::read(&missing).map_err(files::failed("read", &missing)).unwrap_err();
    assert!(e.starts_with(&format!("cannot read {}: ", missing.display())), "{e}");
    assert!(e.len() > format!("cannot read {}: ", missing.display()).len(), "the system's reason follows: {e}");
    // An error that names the file itself is not given the path twice.
    let big = d.join("big");
    std::fs::write(&big, b"12345").unwrap();
    let e = files::read_file_at_most(&big, 2).map_err(files::failed("read", big.clone())).unwrap_err();
    assert_eq!(e, format!("cannot read {}: longer than the limit of 2 bytes", big.display()));
    std::fs::remove_dir_all(&d).unwrap();
}
