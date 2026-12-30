//! What the person set on this page takes effect when they save it: writing it and accepting
//! it are one act of one person. Only that: each file is accepted alone, as the bytes this
//! save wrote, and only over bytes that were already accepted. A change someone else made, one
//! to a file that holds limits, one that deserves a look, or one that cannot be shown whole
//! waits for `cpt ext accept` as before, and the page says why ([`Waits`]; model:
//! docs/formal/boundaries/c15_accept_own_save.py).

use crate::Console;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// One write of a save: the file, the sha256 it was written over (`""`: none) and its new one.
#[derive(Debug, Clone, PartialEq)]
struct Written {
    file: String,
    was: String,
    sha256: String,
}

/// Why what was saved is not in effect yet, as the page is told it.
#[derive(Debug, Clone, PartialEq)]
enum Waits {
    /// Saved over a change nobody accepted.
    Unaccepted,
    /// Something else wrote the file meanwhile, or what it was written over is not known.
    Changed,
    /// The file holds limits: its change is always looked at.
    Guards,
    /// An item deserves a look.
    Look,
    /// Not all of the change can be shown, or cpt did not say what changed.
    NotShown,
    /// cpt did not accept it, in its words.
    Failed(String),
}

impl Waits {
    fn word(&self) -> &'static str {
        match self {
            Waits::Unaccepted => "unaccepted",
            Waits::Changed => "changed",
            Waits::Guards => "guards",
            Waits::Look => "look",
            Waits::NotShown => "not-shown",
            Waits::Failed(_) => "failed",
        }
    }
}

/// What one save wrote: the operator's files, and what is not theirs to accept (labels).
#[derive(Default)]
struct Writes {
    files: Vec<Written>,
    labels: Vec<String>,
}

thread_local! {
    // A save runs on the thread of its request, so its writes are never another save's.
    static WRITES: RefCell<Option<Writes>> = const { RefCell::new(None) };
}

/// Note a write cpt made for the save this thread runs, if it runs one.
pub(crate) fn wrote(file: &str, was: &str, sha256: &str) {
    WRITES.with_borrow_mut(|w| {
        if let Some(w) = w {
            w.files.push(Written { file: file.into(), was: was.into(), sha256: sha256.into() });
        }
    });
}

/// Note a compartment whose label the save this thread runs changed.
pub(crate) fn wrote_label(compartment: &str) {
    WRITES.with_borrow_mut(|w| {
        if let Some(w) = w {
            w.labels.push(compartment.into());
        }
    });
}

/// Run a save of the person's and put what it wrote in effect. The answer's `accept` says
/// whether something still waits for them, and `waits` why; `in_effect`, that nothing of it
/// does. A save that failed half-way says what it did write (`written`): that is the person's
/// too, and left unaccepted it would stop everything cpt runs on its own.
pub(crate) fn save(c: &Console, change: impl FnOnce(&Console) -> Result<Value, String>) -> Result<Value, String> {
    let base = if c.source.acts() { accepted_files(c) } else { None };
    WRITES.set(Some(Writes::default()));
    let out = change(c);
    let writes = WRITES.take().unwrap_or_default();
    let mut v = match out {
        Ok(v) => v,
        Err(e) if writes.files.is_empty() && writes.labels.is_empty() => return Err(e),
        Err(e) => {
            let mut written: Vec<&str> = writes.files.iter().map(|w| w.file.as_str()).collect();
            written.dedup();
            json!({ "saved": false, "problems": [e], "written": written, "labels": writes.labels })
        }
    };
    if !writes.files.is_empty() {
        let waits = in_effect(c, base, &writes.files).err();
        v["accept"] = Value::Bool(waits.is_some());
        v["in_effect"] = Value::Bool(waits.is_none());
        if let Some(w) = waits {
            v["waits"] = json!(w.word());
            if let Waits::Failed(e) = w {
                v["waits_detail"] = json!(e);
            }
        }
    }
    Ok(v)
}

fn in_effect(c: &Console, base: Option<BTreeMap<String, Option<String>>>, writes: &[Written]) -> Result<(), Waits> {
    let files = to_accept(&base.ok_or(Waits::NotShown)?, writes, &shown(c).ok_or(Waits::NotShown)?)?;
    files.iter().try_for_each(|(f, sha)| accept(c, f, sha).map_err(Waits::Failed))
}

/// The sha256 of every file that is as the person accepted it.
fn accepted_files(c: &Console) -> Option<BTreeMap<String, Option<String>>> {
    let v = c.source.json(None, &["ext", "files"], "cpt.ext-files/1").ok()?;
    let state = |f: &Value| match f["state"].as_str() {
        Some("accepted") => f["sha256"].as_str().map(str::to_owned),
        Some("absent") => Some(String::new()),
        _ => None,
    };
    Some(v["items"].as_array()?.iter().filter_map(|f| Some((f["file"].as_str()?.to_owned(), state(f)))).collect())
}

fn shown(c: &Console) -> Option<Value> {
    c.source.json(None, &["ext", "changes"], "cpt.ext-changes/1").ok().map(|v| crate::explain::changes(&v, true))
}

/// The files to accept, each with its sha256: all of the save's, or none of them.
fn to_accept(base: &BTreeMap<String, Option<String>>, writes: &[Written], changes: &Value) -> Result<Vec<(String, String)>, Waits> {
    let mut now: BTreeMap<&str, &str> = BTreeMap::new();
    for w in writes {
        // Over what was accepted, or over this save's own last write of the file.
        let over = match now.get(w.file.as_str()) {
            Some(sha) => *sha,
            None => match base.get(&w.file) {
                Some(state) => state.as_deref().ok_or(Waits::Unaccepted)?,
                None => "",
            },
        };
        if w.sha256.is_empty() || !over.eq_ignore_ascii_case(&w.was) {
            return Err(Waits::Changed);
        }
        now.insert(&w.file, &w.sha256);
    }
    let changed = changes["files"].as_array().ok_or(Waits::NotShown)?;
    let mut out = Vec::new();
    for (file, sha) in now {
        // Not among the changes: saved as it was accepted already.
        let Some(f) = changed.iter().find(|f| f["file"] == file) else { continue };
        if f["change"] == "removed" || !f["sha256"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(sha)) {
            return Err(Waits::Changed);
        }
        // A cpt that does not say it (older) is taken to say yes.
        if f["guards"] != false {
            return Err(Waits::Guards);
        }
        // A file without items (a program, a Cedar policy) is told by its sha256 only.
        let items = f["items"].as_array().filter(|_| f["more"].as_u64().unwrap_or(0) == 0 && (f["change"] == "added" || f["compared"] == true));
        if items.ok_or(Waits::NotShown)?.iter().any(|i| i["warn"] == true) {
            return Err(Waits::Look);
        }
        out.push((file.to_owned(), sha.to_owned()));
    }
    Ok(out)
}

fn accept(c: &Console, file: &str, sha256: &str) -> Result<(), String> {
    c.source.person_run(None, &["ext", "accept", file, "--sha256", sha256]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(file: &str, was: &str, sha: &str) -> Written {
        Written { file: file.into(), was: was.into(), sha256: sha.into() }
    }

    #[test]
    fn only_the_persons_own_bytes_over_accepted_ones_are_taken() {
        let base: BTreeMap<String, Option<String>> =
            [("a".to_owned(), Some("1".to_owned())), ("pending".to_owned(), None), ("absent".to_owned(), Some(String::new()))].into();
        let change = |file: &str, sha: &str, more: Value| {
            let mut f = json!({ "file": file, "sha256": sha, "change": "changed", "compared": true, "guards": false, "more": 0, "items": [{ "warn": false }] });
            f.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({ "files": [f] })
        };
        let ok = change("a", "2", json!({}));
        assert_eq!(to_accept(&base, &[w("a", "1", "2")], &ok), Ok(vec![("a".into(), "2".into())]));
        // Two writes of one save follow each other; the last is what is accepted.
        assert_eq!(to_accept(&base, &[w("a", "1", "x"), w("a", "x", "2")], &ok), Ok(vec![("a".into(), "2".into())]));
        for new in ["absent", "never-named"] {
            assert!(to_accept(&base, &[w(new, "", "2")], &change(new, "2", json!({ "change": "added", "compared": false }))).is_ok(), "{new}");
        }
        // Saved as it was accepted: nothing to accept, and nothing waits.
        assert_eq!(to_accept(&base, &[w("a", "1", "1")], &json!({ "files": [] })), Ok(vec![]));
        // Someone else's bytes under it, before or meanwhile; or over it since.
        assert_eq!(to_accept(&base, &[w("pending", "9", "2")], &change("pending", "2", json!({}))), Err(Waits::Unaccepted));
        assert_eq!(to_accept(&base, &[w("a", "9", "2")], &ok), Err(Waits::Changed));
        assert_eq!(to_accept(&base, &[w("a", "1", "2")], &change("a", "3", json!({}))), Err(Waits::Changed));
        // What deserves a look, or is not shown whole, waits; and the save's other files with it.
        for (more, why) in [
            (json!({ "items": [{ "warn": true }] }), Waits::Look),
            (json!({ "more": 3 }), Waits::NotShown),
            (json!({ "compared": false }), Waits::NotShown),
            (json!({ "items": null }), Waits::NotShown),
            (json!({ "change": "removed" }), Waits::Changed),
            (json!({ "guards": true }), Waits::Guards),
            (json!({ "guards": null }), Waits::Guards),
        ] {
            assert_eq!(to_accept(&base, &[w("a", "1", "2")], &change("a", "2", more.clone())), Err(why), "{more}");
        }
        assert_eq!(to_accept(&base, &[w("a", "1", "2"), w("pending", "9", "2")], &ok), Err(Waits::Unaccepted));
    }
}
