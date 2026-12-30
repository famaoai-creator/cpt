//! What the person set on this page takes effect when they save it: writing it and accepting
//! it are one act of one person. Only that: each file is accepted alone, as the bytes this
//! save wrote, and only over bytes that were already accepted. A change someone else made, a
//! change that deserves a look, or one that cannot be shown whole waits for `cpt ext accept`
//! as before (model: docs/formal/boundaries/c15_accept_own_save.py).

use crate::Console;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// One write of a save: the file, the sha256 it was written over (`""`: none) and its new one.
#[derive(Debug, Clone, PartialEq)]
struct Written {
    file: String,
    was: String,
    sha256: String,
}

thread_local! {
    // A save runs on the thread of its request, so its writes are never another save's.
    static WRITES: RefCell<Option<Vec<Written>>> = const { RefCell::new(None) };
}

/// Note a write cpt made for the save this thread runs, if it runs one.
pub(crate) fn wrote(file: &str, was: &str, sha256: &str) {
    WRITES.with_borrow_mut(|w| {
        if let Some(w) = w {
            w.push(Written { file: file.into(), was: was.into(), sha256: sha256.into() });
        }
    });
}

/// Run a save of the person's and put what it wrote in effect. The answer's `accept` says
/// whether something still waits for them; `in_effect`, that nothing of it does.
pub(crate) fn save(c: &Console, change: impl FnOnce(&Console) -> Result<Value, String>) -> Result<Value, String> {
    let base = if c.source.acts() { accepted_files(c) } else { None };
    WRITES.set(Some(Vec::new()));
    let out = change(c);
    let writes = WRITES.take().unwrap_or_default();
    let mut v = out?;
    if v["saved"] == true && !writes.is_empty() {
        let done = base.and_then(|b| to_accept(&b, &writes, &shown(c)?)).is_some_and(|files| files.iter().all(|(f, sha)| accept(c, f, sha)));
        v["accept"] = Value::Bool(!done);
        v["in_effect"] = Value::Bool(done);
    }
    Ok(v)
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
fn to_accept(base: &BTreeMap<String, Option<String>>, writes: &[Written], changes: &Value) -> Option<Vec<(String, String)>> {
    let mut now: BTreeMap<&str, &str> = BTreeMap::new();
    for w in writes {
        // Over what was accepted, or over this save's own last write of the file.
        let over = match now.get(w.file.as_str()) {
            Some(sha) => *sha,
            None => match base.get(&w.file) {
                Some(state) => state.as_deref()?,
                None => "",
            },
        };
        if w.sha256.is_empty() || !over.eq_ignore_ascii_case(&w.was) {
            return None;
        }
        now.insert(&w.file, &w.sha256);
    }
    let changed = changes["files"].as_array()?;
    let mut out = Vec::new();
    for (file, sha) in now {
        // Not among the changes: saved as it was accepted already.
        let Some(f) = changed.iter().find(|f| f["file"] == file) else { continue };
        let whole = f["more"].as_u64().unwrap_or(0) == 0 && (f["change"] == "added" || f["compared"] == true || f["items"].is_null());
        let look = f["items"].as_array().into_iter().flatten().any(|i| i["warn"] == true);
        if f["change"] == "removed" || !f["sha256"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(sha)) || !whole || look {
            return None;
        }
        out.push((file.to_owned(), sha.to_owned()));
    }
    Some(out)
}

fn accept(c: &Console, file: &str, sha256: &str) -> bool {
    c.source.person_run(None, &["ext", "accept", file, "--sha256", sha256]).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn w(file: &str, was: &str, sha: &str) -> Written {
        Written { file: file.into(), was: was.into(), sha256: sha.into() }
    }

    #[test]
    fn only_the_persons_own_bytes_over_accepted_ones_are_taken() {
        let base: BTreeMap<String, Option<String>> =
            [("a".to_owned(), Some("1".to_owned())), ("pending".to_owned(), None), ("absent".to_owned(), Some(String::new()))].into();
        let change = |file: &str, sha: &str, more: Value| {
            let mut f = json!({ "file": file, "sha256": sha, "change": "changed", "compared": true, "more": 0, "items": [{ "warn": false }] });
            f.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({ "files": [f] })
        };
        let ok = change("a", "2", json!({}));
        assert_eq!(to_accept(&base, &[w("a", "1", "2")], &ok), Some(vec![("a".into(), "2".into())]));
        // Two writes of one save follow each other; the last is what is accepted.
        assert_eq!(to_accept(&base, &[w("a", "1", "x"), w("a", "x", "2")], &ok), Some(vec![("a".into(), "2".into())]));
        for new in ["absent", "never-named"] {
            assert!(to_accept(&base, &[w(new, "", "2")], &change(new, "2", json!({ "change": "added", "compared": false }))).is_some(), "{new}");
        }
        // Saved as it was accepted: nothing to accept, and nothing waits.
        assert_eq!(to_accept(&base, &[w("a", "1", "1")], &json!({ "files": [] })), Some(vec![]));
        // Someone else's bytes under it, before or meanwhile; or over it since.
        assert_eq!(to_accept(&base, &[w("pending", "9", "2")], &change("pending", "2", json!({}))), None);
        assert_eq!(to_accept(&base, &[w("a", "9", "2")], &ok), None);
        assert_eq!(to_accept(&base, &[w("a", "1", "2")], &change("a", "3", json!({}))), None);
        // What deserves a look, or is not shown whole, waits; and the save's other files with it.
        for more in [json!({ "items": [{ "warn": true }] }), json!({ "more": 3 }), json!({ "compared": false }), json!({ "change": "removed" })] {
            assert_eq!(to_accept(&base, &[w("a", "1", "2")], &change("a", "2", more.clone())), None, "{more}");
        }
        assert_eq!(to_accept(&base, &[w("a", "1", "2"), w("pending", "9", "2")], &ok), None);
    }
}
