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
