//! A bundle: a plain folder of copied files and a `manifest.json` that names each with its
//! size and SHA-256, so anyone can check it later. What goes in, and why, is the caller's
//! (a handover to another side, see [`crate::handover`]); this module lists, writes and
//! checks the files the same way for every kind of bundle.
//!
//! A bundle is written in a temporary folder beside its place and renamed when whole, so a
//! half-made bundle is never seen. Each file is read again as it is copied and must be as
//! planned. A check finds what is missing, changed or not named.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const MANIFEST: &str = "manifest.json";
/// The most files one bundle holds.
pub const MAX_FILES: usize = 10_000;

/// One thing a bundle holds: where it is in the bundle, its size and SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl Entry {
    /// The entry of `bytes` at `path` in the bundle.
    pub fn of(path: String, bytes: &[u8]) -> Entry {
        Entry { path, size: bytes.len() as u64, sha256: crate::audit::sha256_hex(bytes) }
    }
}

/// A thing that does not go in a bundle, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub path: String,
    pub why: String,
}

/// Where an entry's bytes come from when the bundle is written.
#[derive(Debug, Clone)]
pub enum Source {
    /// A file, read again (and checked) as it is copied.
    File(PathBuf),
    /// Bytes made when planning (an agenda, lines of the log).
    Bytes(Vec<u8>),
}

/// A place `<kind>.<name>` of a label: its name as cpt names things, its path an absolute
/// folder without `..`.
pub fn check_place(kind: &str, name: &str, path: &Path) -> Result<(), String> {
    crate::name::check(&format!("{kind} place"), name)?;
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("{kind}.{name}: path {} is an absolute folder, without ..", path.display()));
    }
    Ok(())
}

/// Whether `dest` is outside the tree at `root`: by the nearest folder of it that exists,
/// with its links followed.
pub fn outside(root: &Path, dest: &Path) -> Result<bool, String> {
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let mut probe = dest.to_path_buf();
    let mut rest = Vec::new();
    while !probe.exists() {
        rest.push(probe.file_name().map(|n| n.to_owned()));
        if !probe.pop() {
            break;
        }
    }
    let mut real = probe.canonicalize().map_err(|e| format!("{}: {e}", probe.display()))?;
    for n in rest.into_iter().rev().flatten() {
        real.push(n);
    }
    Ok(!real.starts_with(&root) && !root.starts_with(&real))
}

/// The digest of folder `dir` as it is: its files' paths and SHA-256, in order.
pub fn digest(dir: &Path) -> Result<String, String> {
    let mut files = crate::life::plain_files(dir, usize::MAX);
    files.sort();
    let mut lines = String::new();
    for f in files {
        let bytes = fs::read(dir.join(&f)).map_err(|e| format!("{f}: {e}"))?;
        lines.push_str(&format!("{f}\t{}\n", crate::audit::sha256_hex(&bytes)));
    }
    Ok(crate::audit::sha256_hex(lines.as_bytes()))
}

/// Write bundle `id` in folder `place`: every entry from its source, checked against the
/// entry, then the manifest `manifest` (which names the entries). Returns the bundle's
/// folder and the manifest's SHA-256.
pub fn write(place: &Path, id: &str, files: &[Entry], sources: &[Source], manifest: &Value) -> Result<(PathBuf, String), String> {
    if files.len() != sources.len() {
        return Err("a bundle's entries and their sources differ in number".into());
    }
    if files.len() > MAX_FILES {
        return Err(format!("more than {MAX_FILES} files in one bundle"));
    }
    fs::create_dir_all(place).map_err(|e| format!("{}: {e}", place.display()))?;
    let tmp = place.join(format!(".{id}.{}.tmp", std::process::id()));
    let fin = place.join(id);
    if fin.exists() {
        return Err(format!("{} is there already", fin.display()));
    }
    let made = (|| -> Result<String, String> {
        fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        for (e, s) in files.iter().zip(sources) {
            if !plain_rel(&e.path) || e.path == MANIFEST {
                return Err(format!("{}: not a plain path in the bundle", e.path));
            }
            let bytes = match s {
                Source::File(f) => fs::read(f).map_err(|err| format!("{}: {err}", f.display()))?,
                Source::Bytes(b) => b.clone(),
            };
            if crate::audit::sha256_hex(&bytes) != e.sha256 {
                return Err(format!("{} changed since the plan: plan again", e.path));
            }
            let to = tmp.join(&e.path);
            fs::create_dir_all(to.parent().expect("in the bundle")).map_err(cpt_client::files::failed("create the folder of", &to))?;
            fs::write(&to, &bytes).map_err(|err| format!("{}: {err}", to.display()))?;
        }
        let bytes = serde_json::to_vec_pretty(manifest).map_err(|e| e.to_string())?;
        fs::write(tmp.join(MANIFEST), &bytes).map_err(cpt_client::files::failed("write", tmp.join(MANIFEST)))?;
        fs::rename(&tmp, &fin).map_err(|e| format!("{}: {e}", fin.display()))?;
        Ok(crate::audit::sha256_hex(&bytes))
    })();
    match made {
        Ok(sha) => Ok((fin, sha)),
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

/// What a check of a bundle's files found.
#[derive(Debug, Clone, Default)]
pub struct Checked {
    /// The manifest, when it could be read as one of the schemas asked for.
    pub manifest: Option<Value>,
    pub manifest_sha256: Option<String>,
    pub files: usize,
    pub problems: Vec<String>,
    /// The entries not there (also among `problems`): a kind of bundle may allow some (a
    /// backup's part removed when its agreement was disposed of).
    pub missing: Vec<String>,
}

/// Check bundle `dir` against its manifest, whose schema is one of `schemas`: every file
/// there, as named; nothing else.
pub fn check(dir: &Path, schemas: &[&str]) -> Result<Checked, String> {
    let mut c = Checked::default();
    let bytes = match fs::read(dir.join(MANIFEST)) {
        Ok(b) => b,
        Err(e) => {
            c.problems.push(format!("{MANIFEST}: {e}"));
            return Ok(c);
        }
    };
    c.manifest_sha256 = Some(crate::audit::sha256_hex(&bytes));
    let m: Value = match serde_json::from_slice(&bytes) {
        Ok(m) => m,
        Err(e) => {
            c.problems.push(format!("{MANIFEST}: {e}"));
            return Ok(c);
        }
    };
    if !schemas.iter().any(|s| m["schema"] == *s) {
        c.problems.push(format!("{MANIFEST}: schema {} is not {}", m["schema"], schemas.join(" or ")));
        return Ok(c);
    }
    let entries: Vec<Entry> = match serde_json::from_value(m["files"].clone()) {
        Ok(e) => e,
        Err(e) => {
            c.problems.push(format!("{MANIFEST}: files: {e}"));
            c.manifest = Some(m);
            return Ok(c);
        }
    };
    c.manifest = Some(m);
    c.files = entries.len();
    if entries.len() > MAX_FILES {
        c.problems.push(format!("{MANIFEST}: more than {MAX_FILES} files"));
        return Ok(c);
    }
    let mut named = std::collections::BTreeSet::new();
    for e in &entries {
        if !plain_rel(&e.path) || e.path == MANIFEST {
            c.problems.push(format!("{}: not a plain path in the bundle", e.path));
            continue;
        }
        named.insert(e.path.clone());
        let f = dir.join(&e.path);
        let md = match fs::symlink_metadata(&f) {
            Ok(md) if md.is_file() => md,
            _ => {
                c.problems.push(format!("{}: missing", e.path));
                c.missing.push(e.path.clone());
                continue;
            }
        };
        if md.len() != e.size || crate::runtime::sha256_file(&f).map_err(|err| format!("{}: {err}", f.display()))? != e.sha256 {
            c.problems.push(format!("{}: changed since it was packed", e.path));
        }
    }
    let mut there = Vec::new();
    walk_all(dir, dir, &mut there)?;
    for f in there {
        if f != MANIFEST && !named.contains(&f) {
            c.problems.push(format!("{f}: not in the manifest"));
        }
    }
    Ok(c)
}

/// Whether `p` is a plain relative path: no root, `..`, `.` or backslash.
pub fn plain_rel(p: &str) -> bool {
    !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_))) && !p.contains('\\')
}

/// Every entry under `dir` but folders, dot files included (a bundle holds only what it names).
fn walk_all(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    for e in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let e = e.map_err(cpt_client::files::failed("read", dir))?;
        let t = e.file_type().map_err(cpt_client::files::failed("read", e.path()))?;
        if t.is_dir() {
            walk_all(base, &e.path(), out)?;
        } else {
            let rel =
                e.path().strip_prefix(base).map_err(|e| e.to_string())?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>();
            out.push(rel.join("/"));
        }
        if out.len() > MAX_FILES + 1 {
            return Err(format!("more than {MAX_FILES} files under {}", base.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cpt-bundle-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_plain_paths_are_in_a_bundle() {
        assert!(plain_rel("files/out/a.md"));
        for p in ["", "/etc/passwd", "../x", "files/../../x", "files\\x"] {
            assert!(!plain_rel(p), "{p}");
        }
    }

    #[test]
    fn a_place_is_named_as_cpt_names_things_and_is_an_absolute_folder() {
        let abs = std::env::temp_dir().join("srv");
        assert!(check_place("handover", "customer", &abs).is_ok());
        assert!(check_place("handover", "Cust", &abs).unwrap_err().contains("use"));
        assert!(check_place("handover", "-x", &abs).is_err(), "a name never starts with -");
        assert!(check_place("handover", "con", &abs).is_err(), "nor is a Windows device");
        assert!(check_place("handover", "customer", Path::new("rel/h")).unwrap_err().contains("absolute"));
        assert!(check_place("handover", "customer", &abs.join("..").join("h")).unwrap_err().contains("absolute"));
    }

    #[test]
    fn a_written_bundle_checks_and_a_change_or_an_extra_file_is_found() {
        let d = tmp("write");
        let src = d.join("a.txt");
        fs::write(&src, "hello").unwrap();
        let files = vec![Entry::of("files/a.txt".into(), b"hello"), Entry::of("note.json".into(), b"{}")];
        let sources = vec![Source::File(src.clone()), Source::Bytes(b"{}".to_vec())];
        let m = json!({ "schema": "cpt.test/1", "files": files });
        let (fin, sha) = write(&d.join("place"), "b1", &files, &sources, &m).unwrap();
        let c = check(&fin, &["cpt.test/1"]).unwrap();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!((c.files, c.manifest_sha256.as_deref()), (2, Some(sha.as_str())));
        assert!(write(&d.join("place"), "b1", &files, &sources, &m).unwrap_err().contains("already"), "never over a bundle");

        assert!(check(&fin, &["cpt.other/1"]).unwrap().problems[0].contains("schema"));
        fs::write(fin.join("files/a.txt"), "changed").unwrap();
        fs::write(fin.join("extra"), "x").unwrap();
        let c = check(&fin, &["cpt.test/1"]).unwrap();
        assert!(c.problems.iter().any(|p| p.contains("changed since")), "{:?}", c.problems);
        assert!(c.problems.iter().any(|p| p.contains("extra: not in the manifest")), "{:?}", c.problems);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_source_changed_since_the_plan_leaves_no_bundle() {
        let d = tmp("changed");
        let src = d.join("a.txt");
        fs::write(&src, "hello").unwrap();
        let files = vec![Entry::of("files/a.txt".into(), b"hello")];
        fs::write(&src, "later").unwrap();
        let err = write(&d.join("place"), "b1", &files, &[Source::File(src)], &json!({})).unwrap_err();
        assert!(err.contains("plan again"), "{err}");
        assert_eq!(fs::read_dir(d.join("place")).unwrap().count(), 0, "neither the bundle nor its temporary folder");
        let _ = fs::remove_dir_all(&d);
    }
}
