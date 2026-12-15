//! Pinned programs started while other threads start children. A test binary of its own: the
//! children it keeps starting would hold open the scripts that other tests write and run.
#![cfg(unix)]

use cpt_client::pinned::pinned_command;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// Ends the threads that start children, also when an assertion fails.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn pinned_programs_start_while_other_threads_start_children() {
    let dir = tempfile::tempdir().unwrap();
    // Never run itself: only its copies are. A program cpt may run has its execute bit.
    let p = dir.path().join("prog.sh");
    std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let h = cpt_client::sha256_hex(std::fs::read(&p).unwrap());
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let _stop = Stop(&stop);
        for _ in 0..4 {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    assert!(Command::new("true").status().unwrap().success());
                }
            });
        }
        for n in 0..200 {
            let (mut c, _pinned) = pinned_command(p.to_str().unwrap(), &h).unwrap();
            let status = c.status().unwrap_or_else(|e| panic!("start {n}: {e}"));
            assert!(status.success(), "start {n}: {status}");
        }
    });
}
