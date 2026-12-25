//! The commit cpt is built from, for `cpt --version` (the variable `CPT_COMMIT`).
//!
//! Read from git when this folder is a git checkout's top, else `unknown`: a build from an
//! archive without git works the same. A packager who knows the commit says it in
//! `CPT_BUILD_COMMIT`. Changes not yet committed are not told: the commit is where the
//! build started from.

use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
}

/// A commit as git abbreviates or writes it: 7 to 64 hex digits.
fn commit_ok(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn main() {
    println!("cargo:rerun-if-env-changed=CPT_BUILD_COMMIT");
    let dir = std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from).unwrap_or_default();
    let given = std::env::var("CPT_BUILD_COMMIT").ok().filter(|c| commit_ok(c));
    // Only this folder's own repository: an archive unpacked inside another checkout is
    // not that checkout's commit.
    let own = git(&dir, &["rev-parse", "--show-toplevel"]).is_some_and(|top| Path::new(&top).canonicalize().ok() == dir.canonicalize().ok());
    let read = || {
        // Built again when HEAD moves: HEAD itself, and the branch it names.
        for path in ["HEAD", "packed-refs"].iter().map(|p| p.to_string()).chain(git(&dir, &["symbolic-ref", "-q", "HEAD"])) {
            if let Some(file) = git(&dir, &["rev-parse", "--git-path", &path]) {
                println!("cargo:rerun-if-changed={}", dir.join(file).display());
            }
        }
        git(&dir, &["rev-parse", "--short=12", "HEAD"]).filter(|c| commit_ok(c))
    };
    let commit = given.or_else(|| if own { read() } else { None }).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=CPT_COMMIT={}", commit.to_ascii_lowercase());
}
