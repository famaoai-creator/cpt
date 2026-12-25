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

use cpt_client::files::{self, plain_relative as plain};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

const SCHEMA: &str = "cpt.bundle-put/1";

fn main() {
    let answer = match run() {
        Ok(reference) => json!({ "schema": SCHEMA, "ok": true, "ref": reference }),
        Err(e) => json!({ "schema": SCHEMA, "ok": false, "error": e }),
    };
    println!("{answer}");
}

/// The most a request file holds: a few names and paths.
const MAX_REQUEST: u64 = 1 << 20;
/// The most a generation's manifest holds, to compare two of them.
const MAX_MANIFEST: u64 = 64 << 20;

fn run() -> Result<Option<String>, String> {
    let file = std::env::args_os().last().ok_or("no request file")?;
    let req = files::read_file_at_most(std::path::Path::new(&file), MAX_REQUEST).map_err(|e| format!("the request: {e}"))?;
    let req: Value = serde_json::from_slice(&req).map_err(|e| format!("the request: {e}"))?;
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
                // A manifest that cannot be read is not "the same".
                let manifest = |dir: &PathBuf| files::read_file_at_most(&dir.join("manifest.json"), MAX_MANIFEST).map_err(|e| e.to_string());
                if manifest(&dest)? != manifest(&from)? {
                    return Err(format!("{} holds another generation of that name", dest.display()));
                }
                return Ok(Some(generation.display().to_string()));
            }
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            // Whole or nothing: written beside, then renamed.
            let tmp = dir.join(format!(".{}.tmp-{}", generation.display(), std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            // Whole: a link or a special file in the generation fails the put (it is not
            // left out of a backup that then says it succeeded).
            if let Err(e) = files::copy_tree(&from, &tmp) {
                let _ = fs::remove_dir_all(&tmp);
                return Err(e.to_string());
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generation_or_a_part_is_a_plain_relative_path() {
        for good in ["company-a-20261211-b1", "agreements/nda-ab"] {
            assert!(plain(good).is_ok(), "{good}");
        }
        for bad in ["", "..", "../x", "a/../b", "/etc", "./a"] {
            assert!(plain(bad).is_err(), "{bad}");
        }
    }
}
