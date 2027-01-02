//! What of the operator's files changed since the person accepted them, item by item (`cpt ext
//! changes`): a file's name does not say what accepting it allows. For that cpt keeps the text
//! it accepted (`<state>/ext/accepted/<sha256>`, the person's own folder), of files that have
//! items: TOML and JSON. What a program's file holds is told by its sha256 only.
//!
//! A value that may be a secret is never given: the values of `env` and `headers`, and texts
//! under a name like `token`; only a reference (`{secret:<name>}`) is shown as it is.

use super::{accepted_lock, digest, fingerprint, ACCEPTED, MAX_CONFIG_TEXT};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const COPIES: &str = "ext/accepted";
/// At most this many items are told of one file; `more` says how many are not.
const MAX_ITEMS: usize = 200;
/// A longer text is cut, and says by how much.
const MAX_TEXT: usize = 400;
/// What stands for a value that is not told.
pub const HIDDEN: &str = "(hidden)";

fn has_items(file: &str) -> bool {
    file.ends_with(".toml") || file.ends_with(".json")
}

fn copy_of(state: &Path, sha256: &str) -> PathBuf {
    state.join(COPIES).join(sha256)
}

/// `path`'s text, if it is what `sha256` says.
fn text_of(path: &Path, sha256: &str) -> Option<String> {
    let text = cpt_client::files::read_text_at_most(path, MAX_CONFIG_TEXT as u64).ok()?;
    (crate::audit::sha256_hex(text.as_bytes()) == sha256).then_some(text)
}

/// The person accepted the operator's files as `files`: what is kept of that for later.
pub(super) fn accepted(config: &Path, state: &Path, files: &std::collections::BTreeMap<String, String>) {
    keep(config, state, files);
    crate::frame::rules::taken::accepted(config, state, files);
}

/// Keep the text of what was accepted (`files`: path to sha256) and drop the copies of what no
/// longer is. Without a copy the changes are told less well, so a failure here stops nothing.
pub(super) fn keep(config: &Path, state: &Path, files: &BTreeMap<String, String>) {
    let dir = state.join(COPIES);
    let wanted: BTreeMap<&str, &str> = files.iter().filter(|(f, _)| has_items(f)).map(|(f, h)| (h.as_str(), f.as_str())).collect();
    let missing: Vec<_> = wanted.iter().filter(|(h, _)| !dir.join(h).is_file()).collect();
    if !missing.is_empty() && crate::platform::create_private_dir(&dir).is_err() {
        return;
    }
    for (sha256, file) in missing {
        if let Some(text) = text_of(&config.join(file), sha256) {
            let _ = cpt_client::files::replace_private(&dir.join(sha256), text.as_bytes());
        }
    }
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if e.file_name().to_str().is_some_and(|n| cpt_client::sha256_pin(n).is_some() && !wanted.contains_key(n)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// `cpt.ext-changes/1`: each file that is not as accepted, with its items as they were and as
/// they are, and the fingerprint of all the files as shown (`cpt ext accept --shown`).
pub fn changes(root: Option<&Path>, config: &Path, state: &Path) -> Result<Value, crate::CptError> {
    // The first time, the files are taken as they are, as every other look at them does.
    super::standing(root, config, state)?;
    let _lock = accepted_lock(state)?;
    let now = fingerprint(config);
    let accepted: Value = match cpt_client::files::read_file_at_most(&state.join(ACCEPTED), MAX_CONFIG_TEXT as u64) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{ACCEPTED}: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(e) => return Err(format!("{ACCEPTED}: {e}").into()),
    };
    let was: BTreeMap<String, String> = serde_json::from_value(accepted["files"].clone()).unwrap_or_default();
    let mut items = Vec::new();
    let names: std::collections::BTreeSet<&String> = now.keys().chain(was.keys()).collect();
    for file in names {
        let (a, b) = (was.get(file), now.get(file));
        if a == b {
            continue;
        }
        let change = match (a, b) {
            (None, _) => "added",
            (_, None) => "removed",
            _ => "changed",
        };
        let mut row = json!({ "file": file, "change": change, "sha256": b, "guards": super::guards(file), "items": null, "more": 0, "compared": false });
        if has_items(file) {
            let new = match b {
                None => Some(Value::Null),
                Some(h) => {
                    let text = text_of(&config.join(file), h)
                        .ok_or_else(|| crate::CptError::refused(format!("{file} is not readable as text, or changed while it was read: ask again")))?;
                    parse(file, &text)
                }
            };
            // `None`: accepted, but no copy of it was kept.
            let old = match a {
                None => Some(Value::Null),
                Some(h) => text_of(&copy_of(state, h), h).and_then(|t| parse(file, &t)),
            };
            if let Some(new) = new {
                let mut found = Vec::new();
                differences(old.as_ref().unwrap_or(&Value::Null), &new, &mut Vec::new(), &mut found);
                row["more"] = json!(found.len().saturating_sub(MAX_ITEMS));
                found.truncate(MAX_ITEMS);
                row["items"] = json!(found);
                row["compared"] = json!(old.is_some());
            }
        }
        items.push(row);
    }
    Ok(json!({ "accepted": items.is_empty(), "fingerprint": digest(&now), "items": items }))
}

/// The differences between two texts of the operator's file `file` as `cpt ext changes` tells
/// them, and how many more there are.
pub(crate) fn between(file: &str, was: &str, now: &str) -> (Vec<Value>, usize) {
    let of = |text: &str| parse(file, text).unwrap_or(Value::Null);
    let mut found = Vec::new();
    differences(&of(was), &of(now), &mut Vec::new(), &mut found);
    let more = found.len().saturating_sub(MAX_ITEMS);
    found.truncate(MAX_ITEMS);
    (found, more)
}

fn parse(file: &str, text: &str) -> Option<Value> {
    if file.ends_with(".json") {
        return serde_json::from_str(text).ok();
    }
    toml::from_str::<toml::Table>(text).ok().and_then(|t| serde_json::to_value(t).ok())
}

/// The elements of an array of tables by their `name`, if every one has its own.
fn by_name(v: &Value) -> Option<serde_json::Map<String, Value>> {
    let list = v.as_array().filter(|l| !l.is_empty())?;
    let mut out = serde_json::Map::new();
    for x in list {
        let name = x.as_object()?.get("name")?.as_str()?;
        if out.insert(name.to_owned(), x.clone()).is_some() {
            return None;
        }
    }
    Some(out)
}

fn differences(was: &Value, now: &Value, path: &mut Vec<String>, out: &mut Vec<Value>) {
    if was == now {
        return;
    }
    let none = serde_json::Map::new();
    let sides = match (was, now) {
        (Value::Object(a), Value::Object(b)) => Some((a.clone(), b.clone())),
        // A whole file: item by item too.
        (Value::Null, Value::Object(b)) if path.is_empty() => Some((none, b.clone())),
        (Value::Object(a), Value::Null) if path.is_empty() => Some((a.clone(), none)),
        (Value::Array(a), Value::Array(b)) if a.iter().chain(b).all(Value::is_object) && !(a.is_empty() && b.is_empty()) => {
            match (by_name(was).or(a.is_empty().then(Default::default)), by_name(now).or(b.is_empty().then(Default::default))) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => {
                    // Without names: the elements only one side has.
                    let mut one = |from: &[Value], other: &[Value], added: bool| {
                        for x in from.iter().filter(|x| !other.contains(x)) {
                            let (w, n) = if added { (Value::Null, shown(path, x)) } else { (shown(path, x), Value::Null) };
                            out.push(json!({ "path": path, "was": w, "now": n }));
                        }
                    };
                    one(a, b, false);
                    one(b, a, true);
                    return;
                }
            }
        }
        _ => None,
    };
    let Some((a, b)) = sides else {
        out.push(json!({ "path": path, "was": shown(path, was), "now": shown(path, now) }));
        return;
    };
    let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for k in keys {
        path.push(k.clone());
        differences(a.get(k).unwrap_or(&Value::Null), b.get(k).unwrap_or(&Value::Null), path, out);
        path.pop();
    }
}

fn may_be_secret(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    ["token", "secret", "password", "passwd", "api_key", "apikey", "authorization", "credential"].iter().any(|w| k.contains(w))
}

/// A difference with a kit's request, as it may be told: a value that may be a secret is not.
pub fn without_secrets(mut c: crate::merge::Conflict) -> crate::merge::Conflict {
    if c.path.split('.').any(|k| k == "env" || k == "headers" || may_be_secret(k)) && !c.existing.is_empty() {
        c.existing = HIDDEN.into();
    }
    c
}

/// `v` at `path` as it may be told: secrets out, long texts cut.
fn shown(path: &[String], v: &Value) -> Value {
    let hide = path.iter().any(|k| k == "env" || k == "headers") || path.last().is_some_and(|k| may_be_secret(k));
    told(v, hide)
}

fn told(v: &Value, hide: bool) -> Value {
    match v {
        Value::String(s) if hide => {
            let reference = s.strip_prefix("{secret:").and_then(|r| r.strip_suffix('}')).is_some_and(|n| !n.contains(['{', '}']));
            json!(if reference { s } else { HIDDEN })
        }
        Value::String(s) if s.chars().count() > MAX_TEXT => {
            json!(format!("{}… (+{})", s.chars().take(MAX_TEXT).collect::<String>(), s.chars().count() - MAX_TEXT))
        }
        Value::Array(l) => Value::Array(l.iter().map(|x| told(x, hide)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), told(x, hide || k == "env" || k == "headers" || may_be_secret(k)))).collect()),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) if !hide => v.clone(),
        Value::Null => Value::Null,
        _ => json!(HIDDEN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let (config, state) = (t.path().join("config"), t.path().join("state"));
        std::fs::create_dir_all(config.join("ext")).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        (t, config, state)
    }

    fn at<'a>(v: &'a Value, file: &str, path: &[&str]) -> &'a Value {
        let row = v["items"].as_array().unwrap().iter().find(|r| r["file"] == file).unwrap_or_else(|| panic!("{file}: {v}"));
        row["items"].as_array().unwrap().iter().find(|i| i["path"] == json!(path)).unwrap_or_else(|| panic!("{path:?}: {row}"))
    }

    #[test]
    fn a_change_is_told_item_by_item_with_what_was_accepted_and_no_secret() {
        let (_t, config, state) = tree();
        let file = config.join("connections.toml");
        std::fs::write(&file, "[dev]\nkind = \"connector\"\ncommand = \"a\"\nenv = { T = \"plain-secret-1\", G = \"{secret:github}\" }\n").unwrap();
        crate::ext::accept(None, &config, &state, "person:t").unwrap();
        assert_eq!(changes(None, &config, &state).unwrap()["accepted"], true);
        std::fs::write(
            &file,
            "[dev]\nkind = \"connector\"\ncommand = \"b\"\napi_token = \"plain-secret-3\"\nenv = { T = \"plain-secret-2\", G = \"{secret:github}\" }\n[new]\nkind = \"llm\"\nheaders = { A = \"Bearer plain-secret-4\", N = 7 }\n",
        )
        .unwrap();
        std::fs::write(config.join("ext/console.toml"), "[[panel]]\nname = \"p\"\n").unwrap();
        let v = changes(None, &config, &state).unwrap();
        assert_eq!(at(&v, "connections.toml", &["dev", "command"]), &json!({ "path": ["dev", "command"], "was": "a", "now": "b" }));
        assert_eq!(at(&v, "connections.toml", &["dev", "env", "T"])["now"], HIDDEN);
        assert_eq!(at(&v, "connections.toml", &["new"])["now"], json!({ "kind": "llm", "headers": { "A": HIDDEN, "N": HIDDEN } }));
        assert_eq!(at(&v, "ext/console.toml", &["panel"])["now"], json!([{ "name": "p" }]));
        assert!(!v.to_string().contains("plain-secret"), "{v}");
        assert!(!v.to_string().contains("\"G\""), "what did not change is not told: {v}");
        // A named element that changes is told as itself.
        crate::ext::accept(None, &config, &state, "person:t").unwrap();
        std::fs::write(config.join("ext/console.toml"), "[[panel]]\nname = \"p\"\ntitle = \"x\"\n[[panel]]\nname = \"q\"\n").unwrap();
        let v = changes(None, &config, &state).unwrap();
        assert_eq!(at(&v, "ext/console.toml", &["panel", "p", "title"])["was"], Value::Null);
        assert_eq!(at(&v, "ext/console.toml", &["panel", "q"])["now"]["name"], "q");
        // Only the copies of what is accepted stay.
        assert_eq!(std::fs::read_dir(state.join(COPIES)).unwrap().count(), 2);
    }

    #[test]
    fn what_was_accepted_without_a_copy_is_told_whole_and_says_so() {
        let (_t, config, state) = tree();
        std::fs::write(config.join("connections.toml"), "[a]\nkind = \"llm\"\n").unwrap();
        crate::ext::accept(None, &config, &state, "person:t").unwrap();
        std::fs::remove_dir_all(state.join(COPIES)).unwrap();
        // Looked at while it stands as accepted: the copy is made then.
        crate::ext::standing(None, &config, &state).unwrap();
        assert_eq!(std::fs::read_dir(state.join(COPIES)).unwrap().count(), 1);
        std::fs::remove_dir_all(state.join(COPIES)).unwrap();
        std::fs::write(config.join("connections.toml"), "[a]\nkind = \"llm\"\n[b]\nkind = \"llm\"\n").unwrap();
        let v = changes(None, &config, &state).unwrap();
        assert_eq!((&v["items"][0]["compared"], v["items"][0]["items"].as_array().unwrap().len()), (&json!(false), 2), "{v}");
    }

    #[test]
    fn only_what_was_shown_is_accepted() {
        let (_t, config, state) = tree();
        let file = config.join("connections.toml");
        std::fs::write(&file, "[a]\nkind = \"llm\"\n").unwrap();
        crate::ext::accept(None, &config, &state, "person:t").unwrap();
        std::fs::write(&file, "[b]\nkind = \"llm\"\n").unwrap();
        let shown = changes(None, &config, &state).unwrap()["fingerprint"].as_str().unwrap().to_owned();
        std::fs::write(&file, "[c]\nkind = \"llm\"\n").unwrap();
        let e = crate::ext::accept_shown(None, &config, &state, Some(&shown), "person:t").unwrap_err();
        assert!(e.message.contains("changed after they were shown"), "{}", e.message);
        assert!(!crate::ext::standing(None, &config, &state).unwrap().accepted);
        std::fs::write(&file, "[b]\nkind = \"llm\"\n").unwrap();
        crate::ext::accept_shown(None, &config, &state, Some(&shown), "person:t").unwrap();
        assert!(crate::ext::standing(None, &config, &state).unwrap().accepted);
    }
}
