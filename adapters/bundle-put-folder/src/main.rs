#![forbid(unsafe_code)]
//! `cpt-bundle-put-folder`: a sample worker of cpt's backups, a program that speaks
//! `cpt.bundle-put/1` (schemas/cpt.bundle-put-1.schema.json), outside the core. It puts a
//! generation into another plain folder (a second disk, a mounted share), and removes it, or
//! one agreement's part of it, when cpt says so. A worker for encrypted or cloud storage
//! speaks the same contract. Install it: `cargo install --path adapters/bundle-put-folder`,
//! and declare it in `<config>/backup.toml`:
//!
//! ```toml
//! [put.second-disk]
//! command = ["/Users/me/.cargo/bin/cpt-bundle-put-folder"]
//! sha256 = "<its sha256>"
//! env = { CPT_PUT_DIR = "/Volumes/second/cpt" }
//! ```
//!
//! cpt runs it once per call with a cleared environment and the request file as its last
//! argument; it answers one JSON object on stdout (`ok`, or `ok: false` and `error`).
//! * `CPT_PUT_DIR`: the absolute folder the generations go into, one folder each.
//!
//! It only carries what cpt made: it decides nothing.

use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};

const SCHEMA: &str = "cpt.bundle-put/1";

fn main() {
    let answer = match run() {
        Ok(reference) => json!({ "schema": SCHEMA, "ok": true, "ref": reference }),
        Err(e) => json!({ "schema": SCHEMA, "ok": false, "error": e }),
    };
    println!("{answer}");
}

/// A plain relative path (`agreements/nda-ab`, a generation's id): no `..`, not absolute.
fn plain(s: &str) -> Result<&Path, String> {
    let p = Path::new(s);
    if s.is_empty() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("{s:?} is not a plain relative path"));
    }
    Ok(p)
}

fn run() -> Result<Option<String>, String> {
    let file = std::env::args_os().last().ok_or("no request file")?;
    let req: Value = serde_json::from_slice(&fs::read(&file).map_err(|e| format!("the request: {e}"))?).map_err(|e| format!("the request: {e}"))?;
    if req["schema"] != SCHEMA {
        return Err(format!("not a {SCHEMA} request"));
    }
    let dir = PathBuf::from(std::env::var_os("CPT_PUT_DIR").ok_or("CPT_PUT_DIR is not set")?);
    if !dir.is_absolute() {
        return Err("CPT_PUT_DIR is an absolute folder".into());
    }
    let generation = plain(req["generation"].as_str().ok_or("no generation")?)?;
    if generation.components().count() != 1 {
        return Err("a generation is one folder".into());
    }
    let dest = dir.join(generation);
    match req["op"].as_str() {
        Some("put") => {
            let from = PathBuf::from(req["folder"].as_str().ok_or("no folder")?);
            if dest.join("manifest.json").is_file() {
                // Already put: the same generation, or a refusal.
                if fs::read(dest.join("manifest.json")).ok() != fs::read(from.join("manifest.json")).ok() {
                    return Err(format!("{} holds another generation of that name", dest.display()));
                }
                return Ok(Some(generation.display().to_string()));
            }
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            // Whole or nothing: written beside, then renamed.
            let tmp = dir.join(format!(".{}.tmp-{}", generation.display(), std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            copy(&from, &tmp)?;
            fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            Ok(Some(generation.display().to_string()))
        }
        Some("remove") => {
            let target = match req["part"].as_str() {
                Some(part) => dest.join(plain(part)?),
                None => dest,
            };
            // Not there is no error: it is gone either way.
            match fs::remove_dir_all(&target) {
                Ok(()) => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("{}: {e}", target.display())),
            }
        }
        _ => Err("op is put or remove".into()),
    }
}

/// Copy folder `from` to `to`: its plain files and folders, never through a link.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let t = e.file_type().map_err(|e| e.to_string())?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if t.is_dir() {
            copy(&src, &dst)?;
        } else if t.is_file() {
            fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_relative_paths_name_a_generation_or_a_part() {
        for good in ["company-a-20261211-b1", "agreements/nda-ab"] {
            assert!(plain(good).is_ok(), "{good}");
        }
        for bad in ["", "..", "../x", "a/../b", "/etc", "./a"] {
            assert!(plain(bad).is_err(), "{bad}");
        }
    }
}
