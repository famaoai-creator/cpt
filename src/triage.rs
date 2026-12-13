//! What an item that came in asks of whom: the classifier says, beside the compartment, whether
//! it needs doing (action), is only to know (info) or is nothing to keep (noise); for an
//! action, who does it — the person whose inbox it is (me), someone named (a person in
//! charge), or the organisation as a whole (org) — what, and by when.
//!
//! * Only an action that is the person's own comes to them: a note in their queue
//!   (`cpt queue`), under the compartment the item went to. Actions of others are kept to
//!   follow up, not sent to the person; info and noise are kept as a list to read.
//! * The triage is the compartment's information (it is read from the item): it is kept in the
//!   state folder under that compartment, and its words never go to the audit log (only the
//!   kind and who).
//! * `cpt intake triage` lists it; `cpt intake triage done <item>` closes an action.
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub use cpt_services::triage::{is_triage_line, line, Filter, Kind, Triage, Who, ASK};

pub fn parse(answer: &str) -> Option<Triage> {
    cpt_services::triage::parse(answer, |date| crate::clock::parse(date).is_some())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub tree: String,
    /// `<compartment>/<source>/<sid>`: where it is now.
    pub item: String,
    pub path: String,
    /// Where it came in (`self/mail`).
    pub came_from: String,
    #[serde(flatten)]
    pub triage: Triage,
    pub at: i64,
    #[serde(default)]
    pub done: Option<String>,
    /// The note in the person's queue, for their own actions.
    #[serde(default)]
    pub question: Option<String>,
}

fn file(state: &Path, c: &CompartmentId) -> PathBuf {
    state.join("intake").join(c.as_str()).join("triage.json")
}

fn with_entries<T>(state: &Path, c: &CompartmentId, f: impl FnOnce(&Path, Vec<Entry>) -> Result<T, String>) -> Result<T, String> {
    let p = file(state, c);
    let dir = p.parent().expect("in a folder");
    crate::platform::create_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _lock = crate::platform::lock_file(&dir.join(".triage.lock"))?;
    let v: Vec<Entry> = match fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    f(&p, v)
}

fn update<T>(state: &Path, c: &CompartmentId, f: impl FnOnce(&mut Vec<Entry>) -> Result<T, String>) -> Result<T, String> {
    with_entries(state, c, |p, mut v| {
        let out = f(&mut v)?;
        crate::channel::write_json(p, &serde_json::to_value(&v).map_err(|e| e.to_string())?)?;
        Ok(out)
    })
}

/// The subject of the queue note of an action.
fn subject(item: &str) -> String {
    format!("triage:{item}")
}

/// Keep the triage of `item`, now in compartment `c` at `path`; an action of the person's own
/// becomes a note in their queue.
#[allow(clippy::too_many_arguments)]
pub fn record(root: &Path, state: &Path, c: &CompartmentId, item: &str, path: &str, came_from: &str, t: &Triage, now: i64) -> Result<Option<String>, String> {
    let tree = crate::store::tree_identity(root)?;
    let question = if t.mine() {
        let due = t.due.as_deref().map(|d| format!(", due {d}")).unwrap_or_default();
        let title =
            format!("to do (you){due}: {} — {item} ({path}); when it is done: cpt intake triage done {item}", t.todo.as_deref().unwrap_or("see the item"));
        Some(crate::queue::put_referenced(
            Some(root),
            state,
            c,
            crate::queue::Kind::Inform,
            &title,
            &[],
            "cpt triage",
            false,
            false,
            now,
            Some(&subject(item)),
            true,
        )?)
    } else {
        None
    };
    update(state, c, |v| {
        v.retain(|e| e.tree != tree || e.item != item);
        v.push(Entry {
            tree,
            item: item.into(),
            path: path.into(),
            came_from: came_from.into(),
            triage: t.clone(),
            at: now,
            done: None,
            question: question.clone(),
        });
        Ok(())
    })?;
    Ok(question)
}

/// The triage of every compartment (or of `only`), soonest due first.
pub fn list(root: &Path, state: &Path, only: Option<&CompartmentId>, f: Filter) -> Result<Vec<Value>, String> {
    let tree = crate::store::tree_identity(root)?;
    let mut rows = Vec::new();
    for c in crate::intake::compartments(root)? {
        if only.is_some_and(|o| o != &c.id) || !file(state, &c.id).is_file() {
            continue;
        }
        for e in with_entries(state, &c.id, |_, v| Ok(v))? {
            if e.tree != tree {
                continue;
            }
            if !f.includes(&e.triage, e.done.is_none()) {
                continue;
            }
            let who = match &e.triage.who {
                Some(Who::Me) => json!("me"),
                Some(Who::Org) => json!("org"),
                Some(Who::Person(p)) => json!(p),
                None => Value::Null,
            };
            let sort = (e.triage.due.is_none(), e.triage.due.clone(), e.at);
            rows.push((
                sort,
                json!({ "compartment": c.id, "item": e.item, "path": c.dir.join(&e.path), "came_from": e.came_from, "kind": e.triage.kind, "who": who,
                        "todo": e.triage.todo, "due": e.triage.due, "done": e.done, "question": e.question, "at": crate::clock::rfc3339(e.at) }),
            ));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(rows.into_iter().map(|x| x.1).collect())
}

/// Close the action of `item` (`<compartment>/<source>/<sid>`): it is done, by `by`.
pub fn done(root: &Path, state: &Path, item: &str, by: &str, now: i64) -> Result<Value, String> {
    let c = CompartmentId::new(item.split('/').next().unwrap_or_default())?;
    let tree = crate::store::tree_identity(root)?;
    let q = update(state, &c, |v| {
        let e = v.iter_mut().find(|e| e.tree == tree && e.item == item).ok_or(format!("no triage of {item} (cpt intake triage all lists them)"))?;
        e.done = Some(by.into());
        Ok(e.question.clone())
    })?;
    if q.is_some() {
        crate::queue::close_subject(root, state, &subject(item), by, now)?;
    }
    Ok(json!({ "item": item, "done": by }))
}

/// What the audit log keeps of a triage: its kind and whose it is, not its words or names.
pub fn logged(t: Option<&Triage>) -> Value {
    t.map(|t| {
        let who = match &t.who {
            Some(Who::Me) => "me",
            Some(Who::Person(_)) => "person",
            Some(Who::Org) => "org",
            None => "",
        };
        json!({ "kind": t.kind, "who": who, "due": t.due })
    })
    .unwrap_or(Value::Null)
}
