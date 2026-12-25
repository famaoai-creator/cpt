//! Definitions: typed data a compartment installs for itself, one file each (`cpt def`).
//!
//! A definition is a TOML file that says what type it is and what it is called:
//!
//! ```toml
//! schema = "cpt.glossary/1"   # cpt.<type>/<version>
//! name = "staff"              # lowercase letters, digits, '-' and '_' (crate::name::ok)
//! description = "names of the people we work with"   # optional
//! # ...anything the type needs
//! ```
//!
//! What a type means (a design, a glossary, minutes rules, a source ledger) is the business of
//! the kits and programs that use it: cpt checks only the shape above, the size and that the
//! text is TOML, and never reads the rest. A compartment may hold several definitions of one
//! type.
//!
//! Definitions live in the compartment's own `defs/` area (`defs/<schema>/<name>.toml`), so
//! they stay inside its boundary: its sessions read them like any of its files (and every
//! compartment reads common's), no other compartment does, and no session writes there.
//! Adding, changing and removing one is the person's decision, which a rule may delegate
//! (`decision = "define"`, per compartment). Each change is in the audit log with the type,
//! the name and the sha256 of the text, never the text.

use crate::label::CompartmentId;
use crate::locate::Location;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The area of a compartment that holds its definitions.
pub const DIR: &str = "defs";
/// The decision (and the audit log's access) of a change.
pub const ACCESS: &str = "define";
/// The largest definition cpt takes.
pub const MAX_BYTES: usize = 256 * 1024;

/// Whether `s` is a definition type: `cpt.<type>/<version>`, the type lowercase letters, digits
/// and '-' (a letter first, at most 48), the version a number from 1.
pub fn type_ok(s: &str) -> bool {
    let Some((slug, n)) = s.strip_prefix("cpt.").and_then(|r| r.split_once('/')) else { return false };
    let slug_ok = !slug.is_empty()
        && slug.len() <= 48
        && slug.starts_with(|c: char| c.is_ascii_lowercase())
        && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let n_ok = !n.is_empty() && n.len() <= 6 && !n.starts_with('0') && n.chars().all(|c| c.is_ascii_digit());
    slug_ok && n_ok
}

/// Whether `s` is a definition name: lowercase letters, digits, '-' and '_', a letter or digit
/// first, at most 63 ([`crate::name::ok`]).
pub fn name_ok(s: &str) -> bool {
    crate::name::ok(s)
}

/// What cpt reads of a definition: its type, name and description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub kind: String,
    pub name: String,
    pub description: Option<String>,
}

/// The head of definition `text`, if it is one: TOML, at most [`MAX_BYTES`], with a valid
/// `schema` and `name` (and `description`, if any, a short text). The rest is not read.
pub fn check(text: &str) -> Result<Head, String> {
    if text.len() > MAX_BYTES {
        return Err(format!("a definition is at most {MAX_BYTES} bytes; this one has {}", text.len()));
    }
    let t: toml::Table = toml::from_str(text).map_err(|e| format!("a definition is TOML: {e}"))?;
    let kind = t.get("schema").and_then(toml::Value::as_str).ok_or("a definition says its type: schema = \"cpt.<type>/<version>\"")?;
    if !type_ok(kind) {
        return Err(format!("schema {kind:?}: cpt.<type>/<version>, the type lowercase letters, digits and '-' (e.g. cpt.glossary/1)"));
    }
    let name = t.get("name").and_then(toml::Value::as_str).ok_or("a definition has a name: name = \"<name>\"")?;
    if !name_ok(name) {
        return Err(format!("name {name:?}: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63"));
    }
    let description = match t.get("description") {
        None => None,
        Some(toml::Value::String(d)) if d.len() <= 500 => Some(d.clone()),
        Some(_) => return Err("description: a text of at most 500 bytes".into()),
    };
    Ok(Head { kind: kind.to_owned(), name: name.to_owned(), description })
}

/// Where definition `kind`/`name` of the compartment in `dir` is kept.
fn path_of(dir: &Path, kind: &str, name: &str) -> PathBuf {
    dir.join(DIR).join(kind).join(format!("{name}.toml"))
}

/// The folders down to a definition, none a link (a link there could point anywhere).
fn no_links(dir: &Path, kind: &str) -> Result<(), String> {
    let mut p = dir.join(DIR);
    for part in std::iter::once("").chain(kind.split('/')) {
        if !part.is_empty() {
            p = p.join(part);
        }
        if fs::symlink_metadata(&p).is_ok_and(|m| !m.is_dir()) {
            return Err(format!("{} is not a folder; a person fixes it", p.display()));
        }
    }
    Ok(())
}

fn folder(root: &Path, c: &CompartmentId, active: bool) -> Result<PathBuf, crate::CptError> {
    if active {
        return crate::intake::compartments(root)?
            .into_iter()
            .find(|x| &x.id == c)
            .map(|x| x.dir)
            .ok_or_else(|| crate::CptError::not_found(format!("'{c}' is not an active compartment")));
    }
    crate::run::compartments(root)?.into_iter().find(|(x, _)| x == c).map(|(_, d)| d).ok_or_else(|| crate::CptError::not_found(format!("no compartment '{c}'")))
}

fn summary(c: &CompartmentId, kind: &str, name: &str, path: &Path, text: &str) -> Value {
    let head = check(text);
    // A file placed by hand whose head does not match where it is: shown, with the reason.
    let error = match &head {
        Ok(h) if h.kind != kind || h.name != name => Some(format!("it says {} '{}' but is kept as {kind} '{name}'", h.kind, h.name)),
        Ok(_) => None,
        Err(e) => Some(e.clone()),
    };
    json!({ "compartment": c, "type": kind, "name": name, "description": head.ok().and_then(|h| h.description),
            "sha256": crate::audit::sha256_hex(text.as_bytes()), "bytes": text.len(), "path": path, "error": error })
}

/// The definitions of `compartments` (every compartment's when `None`), of type `kind` if given.
pub fn list(root: &Path, compartments: Option<&[CompartmentId]>, kind: Option<&str>) -> Result<Vec<Value>, String> {
    if let Some(k) = kind.filter(|k| !type_ok(k)) {
        return Err(format!("--type {k:?}: cpt.<type>/<version>"));
    }
    let mut out = Vec::new();
    for (c, dir) in crate::run::compartments(root)? {
        if compartments.is_some_and(|cs| !cs.contains(&c)) {
            continue;
        }
        let base = dir.join(DIR);
        let Ok(slugs) = fs::read_dir(&base) else { continue };
        let mut found = Vec::new();
        for s in slugs.flatten() {
            let slug = s.file_name().to_string_lossy().into_owned();
            let Ok(versions) = fs::read_dir(s.path()) else { continue };
            for v in versions.flatten() {
                let k = format!("{slug}/{}", v.file_name().to_string_lossy());
                if !type_ok(&k) || kind.is_some_and(|want| want != k) || no_links(&dir, &k).is_err() {
                    continue;
                }
                let Ok(files) = fs::read_dir(v.path()) else { continue };
                for f in files.flatten() {
                    let file = f.file_name().to_string_lossy().into_owned();
                    let Some(name) = file.strip_suffix(".toml").filter(|n| name_ok(n)) else { continue };
                    if !fs::symlink_metadata(f.path()).is_ok_and(|m| m.is_file()) {
                        continue;
                    }
                    let text = fs::read_to_string(f.path()).unwrap_or_default();
                    found.push(summary(&c, &k, name, &f.path(), &text));
                }
            }
        }
        found.sort_by(|a, b| (a["type"].as_str(), a["name"].as_str()).cmp(&(b["type"].as_str(), b["name"].as_str())));
        out.extend(found);
    }
    Ok(out)
}

/// Definition `kind`/`name` of `c`, with its text and its content as JSON (as written: cpt
/// does not read it).
pub fn show(root: &Path, c: &CompartmentId, kind: &str, name: &str) -> Result<Value, crate::CptError> {
    if !type_ok(kind) || !name_ok(name) {
        return Err(format!("type {kind:?}, name {name:?}: write the type as cpt.<type>/<version> (e.g. cpt.glossary/1), and a name of lowercase letters, digits, '-' and '_', a letter or digit first, at most 63").into());
    }
    let dir = folder(root, c, false)?;
    no_links(&dir, kind)?;
    let path = path_of(&dir, kind, name);
    let text = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?,
        _ => return Err(crate::CptError::not_found(format!("no definition {kind} '{name}' in '{c}'; cpt def list shows them"))),
    };
    let mut v = summary(c, kind, name, &path, &text);
    v["content"] = toml::from_str::<toml::Table>(&text).ok().and_then(|t| serde_json::to_value(t).ok()).unwrap_or(Value::Null);
    v["text"] = json!(text);
    Ok(v)
}

/// The text of `file` (relative to `cwd`), to be a definition of `c`: not another
/// compartment's file, nor one carrying another compartment's information (that goes by
/// share or release, not by a definition), and at most [`MAX_BYTES`].
pub fn read_source(root: &Path, c: &CompartmentId, file: &Path, cwd: &Path) -> Result<String, crate::CptError> {
    proposal_source(root, c, file, cwd, false)
}

/// Where `file` (relative to `cwd`) is, when it may become `what` in `c`: not another
/// compartment's file, nor one carrying another compartment's information; for a session,
/// one of its own compartment or common only.
pub(crate) fn source_path(root: &Path, c: &CompartmentId, file: &Path, cwd: &Path, in_session: bool, what: &str) -> Result<PathBuf, crate::CptError> {
    let r = crate::locate::locate(file, cwd)?;
    if let Location::Compartment { label, root: its_root, .. } = &r.location {
        let owner = &label.compartment;
        if its_root != root || (owner != c && !owner.is_common()) {
            return Err(format!(
                "{} is a file of compartment '{owner}': {what} is not taken from another compartment's folder (share it to '{c}' first)",
                r.path.display()
            )
            .into());
        }
        if let Some(s) = crate::origin::of_path(root, &r.path)?.into_iter().find(|s| &s.owner != c) {
            return Err(crate::CptError::refused(format!(
                "{} carries information from '{}' (agreement {}): it does not become {what}",
                r.path.display(),
                s.owner,
                s.agreement
            )));
        }
    } else if in_session {
        return Err(crate::CptError::refused(format!("a session proposes definitions from files of {c} or common only")));
    }
    Ok(r.path)
}

/// A session may only supply a file in its own compartment or common.
pub fn proposal_source(root: &Path, c: &CompartmentId, file: &Path, cwd: &Path, in_session: bool) -> Result<String, crate::CptError> {
    let path = source_path(root, c, file, cwd, in_session, &format!("a definition of '{c}'"))?;
    let m = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !m.is_file() {
        return Err(format!("{}: not a file", path.display()).into());
    }
    if m.len() > MAX_BYTES as u64 {
        return Err(format!("a definition is at most {MAX_BYTES} bytes; {} has {}", path.display(), m.len()).into());
    }
    let bytes = cpt_client::files::read_file_at_most(&path, MAX_BYTES as u64).map_err(cpt_client::files::failed("read", &path))?;
    Ok(String::from_utf8(bytes).map_err(|_| format!("{}: a definition is UTF-8 text", path.display()))?)
}

/// Definition `text` (read from `file`), checked by the filters as an inbox item is (stage
/// `intake`, as `cpt act read` checks what comes in): every session of `c` reads its
/// definitions, so text a filter finds anything in (injected instructions, a secret) does
/// not become one until a person lets it through (`cpt filter pass`); refused text never.
pub fn filtered(root: &Path, config: &Path, state: &Path, c: &CompartmentId, file: &Path, text: &str) -> Result<(), crate::CptError> {
    let o = crate::filter::check(root, config, state, c, "intake", text.as_bytes(), json!({ "definition": file }))?;
    match o.effective() {
        crate::filter::Verdict::Pass => Ok(()),
        crate::filter::Verdict::Refuse => Err(crate::CptError::refused(format!(
            "a filter refuses {} ({}): it does not become a definition of '{c}'; change the text (cpt filter list {c} shows what was found)",
            file.display(),
            o.flags().join(", ")
        ))),
        _ => Err(crate::CptError::refused(format!(
            "a filter found {} in {}: a definition every session of '{c}' reads is not taken from it as is; read it, and if it is right a person lets it through with cpt filter pass {c} {} --reason \"…\", then runs this again",
            o.flags().join(", "),
            file.display(),
            o.sha256
        ))),
    }
}

/// How [`put`] writes.
#[derive(Debug, Clone, Copy)]
pub enum Put<'a> {
    /// A new definition: one of the same type and name is not overwritten.
    Add,
    /// An existing one; `was`: the sha256 it had when it was read (changed meanwhile: refused).
    Change { was: Option<&'a str> },
}

/// Where definition `h` of active compartment `c` is kept (`<compartment folder>/defs/<type>/
/// <name>.toml`), and its text now (`None`: there is none).
pub(crate) fn current(root: &Path, c: &CompartmentId, h: &Head) -> Result<(PathBuf, Option<Vec<u8>>), crate::CptError> {
    let dir = folder(root, c, true)?;
    no_links(&dir, &h.kind)?;
    let path = path_of(&dir, &h.kind, &h.name);
    let before = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => Some(cpt_client::files::read_file_at_most(&path, MAX_BYTES as u64).map_err(cpt_client::files::failed("read", &path))?),
        Ok(_) => return Err(format!("{} is not a file; a person fixes it", path.display()).into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", path.display()).into()),
    };
    Ok((path, before))
}

/// Write definition `text` into active compartment `c`, decided by `by`. Recorded in the
/// audit log with its type, name and sha256.
pub fn put(root: &Path, c: &CompartmentId, text: &str, how: Put, by: &str) -> Result<Value, crate::CptError> {
    let h = check(text)?;
    // Serialize the version check and replacement with direct edits and removals.
    let _lock = crate::label::lock(root, c.as_str())?;
    let (path, before) = current(root, c, &h)?;
    let dir = folder(root, c, true)?;
    let before_sha = before.as_deref().map(crate::audit::sha256_hex);
    match (how, &before_sha) {
        (Put::Add, Some(_)) => return Err(format!("'{c}' already has {} '{}': change it with cpt def change", h.kind, h.name).into()),
        (Put::Change { .. }, None) => {
            return Err(crate::CptError::not_found(format!("no definition {} '{}' in '{c}'; add it with cpt def add", h.kind, h.name)))
        }
        (Put::Change { was: Some(w) }, Some(b)) if w != b.as_str() => {
            return Err(format!("{} '{}' of '{c}' changed since it was read: read it again", h.kind, h.name).into())
        }
        _ => {}
    }
    let sha = crate::audit::sha256_hex(text.as_bytes());
    if before_sha.as_deref() == Some(sha.as_str()) {
        let mut v = summary(c, &h.kind, &h.name, &path, text);
        v["changed"] = json!(false);
        return Ok(v);
    }
    let folder = path.parent().expect("a definition's folder");
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    no_links(&dir, &h.kind)?;
    let event = if before_sha.is_some() { "def-changed" } else { "def-added" };
    crate::audit::append(
        root,
        &json!({ "tool": "cpt def", "access": ACCESS, "event": event, "allowed": true, "compartment": c, "type": h.kind, "name": h.name,
                 "sha256": sha, "before_sha256": before_sha, "bytes": text.len(), "by": by }),
    )?;
    crate::intake::write_whole(&path, text.as_bytes())?;
    let mut v = summary(c, &h.kind, &h.name, &path, text);
    v["changed"] = json!(true);
    v["before_sha256"] = json!(before_sha);
    Ok(v)
}

/// Remove definition `kind`/`name` of active compartment `c`, decided by `by`.
pub fn remove(root: &Path, c: &CompartmentId, kind: &str, name: &str, by: &str) -> Result<Value, crate::CptError> {
    if !type_ok(kind) || !name_ok(name) {
        return Err(format!("type {kind:?}, name {name:?}: write the type as cpt.<type>/<version> (e.g. cpt.glossary/1), and a name of lowercase letters, digits, '-' and '_', a letter or digit first, at most 63").into());
    }
    let _lock = crate::label::lock(root, c.as_str())?;
    let dir = folder(root, c, true)?;
    no_links(&dir, kind)?;
    let path = path_of(&dir, kind, name);
    let text = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?,
        _ => return Err(crate::CptError::not_found(format!("no definition {kind} '{name}' in '{c}'; cpt def list shows them"))),
    };
    let sha = crate::audit::sha256_hex(&text);
    crate::audit::append(
        root,
        &json!({ "tool": "cpt def", "access": ACCESS, "event": "def-removed", "allowed": true, "compartment": c, "type": kind, "name": name,
                 "sha256": sha, "by": by }),
    )?;
    fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(json!({ "compartment": c, "type": kind, "name": name, "sha256": sha, "path": path, "removed": true }))
}

#[cfg(test)]
mod shape {
    use super::*;

    #[test]
    fn types_and_names_have_one_shape() {
        for ok in ["cpt.glossary/1", "cpt.minutes-format/1", "cpt.source-ledger/12", "cpt.a1/3"] {
            assert!(type_ok(ok), "{ok}");
        }
        for bad in [
            "glossary/1",
            "cpt.glossary",
            "cpt.glossary/0",
            "cpt.glossary/01",
            "cpt.Glossary/1",
            "cpt./1",
            "cpt.1x/1",
            "cpt.a/b/1",
            "cpt.a/1/x",
            "x.glossary/1",
        ] {
            assert!(!type_ok(bad), "{bad}");
        }
        assert!(name_ok("staff") && name_ok("2026_terms") && !name_ok("../x") && !name_ok("A") && !name_ok("-x") && !name_ok(""));
    }
}
