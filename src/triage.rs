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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Action,
    Info,
    Noise,
}

/// Who does an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// The person whose inbox it came into.
    Me,
    /// Someone named: a person in charge, by name or role.
    Person(String),
    /// The organisation, a team, no one named.
    Org,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Triage {
    pub kind: Kind,
    #[serde(default)]
    pub who: Option<Who>,
    #[serde(default)]
    pub todo: Option<String>,
    /// YYYY-MM-DD.
    #[serde(default)]
    pub due: Option<String>,
}

impl Triage {
    pub fn mine(&self) -> bool {
        self.kind == Kind::Action && self.who == Some(Who::Me)
    }
}

/// What the classifier is asked to add to its answer.
pub const ASK: &str = "\nThen, on their own lines:\n\
KIND: action | info | noise   (action: someone has to do something about it; info: worth keeping to read; noise: nothing to keep, such as advertising or automatic notices)\n\
WHO: me | <name or role of the person in charge> | org   (for an action: me when the person this inbox belongs to must do it themselves, \
such as a request addressed to them, a reply only they can give, an approval in their name; the name or role when someone else is in charge; \
org when the team or the organisation does it and no one is named)\n\
TODO: what is to be done, in one line, in the language of the item (for an action)\n\
DUE: the date it is due, YYYY-MM-DD, or none";

const KEYS: [&str; 4] = ["kind", "who", "todo", "due"];

/// Whether a line of the answer is one of the triage lines.
pub fn is_triage_line(line: &str) -> bool {
    key_of(line).is_some()
}

fn key_of(line: &str) -> Option<(&'static str, String)> {
    let l = line.trim().trim_start_matches(['-', '*', ' ']).trim_matches('*');
    let (k, v) = l.split_once(':').or_else(|| l.split_once('：'))?;
    let k = k.trim().trim_matches('*').to_lowercase();
    KEYS.iter().find(|x| **x == k).map(|x| (*x, v.trim().trim_matches('*').trim().to_owned()))
}

fn kind_of(v: &str) -> Option<Kind> {
    let v = v.to_lowercase();
    let first = v.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).unwrap_or_default().to_owned();
    match first.as_str() {
        "action" | "要対応" | "対応" => Some(Kind::Action),
        "info" | "information" | "情報" => Some(Kind::Info),
        "noise" | "none" | "不要" => Some(Kind::Noise),
        _ => None,
    }
}

fn who_of(v: &str) -> Option<Who> {
    let t = v.trim().trim_matches(['"', '\'', '「', '」']);
    if t.is_empty() {
        return None;
    }
    let first = t.split(|c: char| c.is_whitespace() || c == '(' || c == '（').next().unwrap_or_default().to_lowercase();
    match first.as_str() {
        "me" | "自分" | "私" | "本人" => Some(Who::Me),
        "org" | "organisation" | "organization" | "team" | "組織" | "チーム" => Some(Who::Org),
        "none" | "n/a" | "-" => None,
        _ => Some(Who::Person(t.chars().take(80).collect())),
    }
}

fn due_of(v: &str) -> Option<String> {
    // The first YYYY-MM-DD in the value.
    let b: Vec<char> = v.chars().collect();
    (0..b.len().saturating_sub(9)).map(|i| b[i..i + 10].iter().collect::<String>()).find(|s| {
        let c: Vec<char> = s.chars().collect();
        c.iter().enumerate().all(|(i, ch)| if i == 4 || i == 7 { *ch == '-' } else { ch.is_ascii_digit() })
    })
}

/// The triage in a classifier's answer, if it gave one.
pub fn parse(answer: &str) -> Option<Triage> {
    let mut t = Triage { kind: Kind::Info, who: None, todo: None, due: None };
    let mut kind = None;
    for (k, v) in answer.lines().filter_map(key_of) {
        match k {
            "kind" => kind = kind.or(kind_of(&v)),
            "who" => t.who = t.who.or(who_of(&v)),
            "todo" => {
                let v: String = v.chars().take(300).collect();
                if !v.is_empty() && !matches!(v.to_lowercase().as_str(), "none" | "n/a" | "-") {
                    t.todo.get_or_insert(v);
                }
            }
            "due" => t.due = t.due.or(due_of(&v)),
            _ => {}
        }
    }
    t.kind = kind?;
    if t.kind != Kind::Action {
        t.who = None;
    }
    Some(t)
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

fn with<T>(state: &Path, c: &CompartmentId, f: impl FnOnce(&mut Vec<Entry>) -> Result<T, String>) -> Result<T, String> {
    let p = file(state, c);
    let dir = p.parent().expect("in a folder");
    crate::platform::create_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _lock = crate::platform::lock_file(&dir.join(".triage.lock"))?;
    let mut v: Vec<Entry> = match fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let out = f(&mut v)?;
    crate::channel::write_json(&p, &serde_json::to_value(&v).map_err(|e| e.to_string())?)?;
    Ok(out)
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
    with(state, c, |v| {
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

/// Which entries to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Open actions of the person's own.
    Mine,
    /// Open actions of someone named or of the organisation: to follow up.
    Others,
    Info,
    /// Everything, done and noise included.
    All,
}

impl Filter {
    pub fn parse(s: &str) -> Result<Filter, String> {
        Ok(match s {
            "me" | "mine" => Filter::Mine,
            "others" | "follow" => Filter::Others,
            "info" => Filter::Info,
            "all" => Filter::All,
            _ => return Err(format!("{s:?}: me, others, info or all")),
        })
    }
}

/// The triage of every compartment (or of `only`), soonest due first.
pub fn list(root: &Path, state: &Path, only: Option<&CompartmentId>, f: Filter) -> Result<Vec<Value>, String> {
    let tree = crate::store::tree_identity(root)?;
    let mut rows: Vec<(String, Value)> = Vec::new();
    for c in crate::intake::compartments(root)? {
        if only.is_some_and(|o| o != &c.id) || !file(state, &c.id).is_file() {
            continue;
        }
        for e in with(state, &c.id, |v| Ok(v.clone()))? {
            if e.tree != tree {
                continue;
            }
            let open = e.done.is_none();
            let keep = match f {
                Filter::Mine => open && e.triage.mine(),
                Filter::Others => open && e.triage.kind == Kind::Action && !e.triage.mine(),
                Filter::Info => e.triage.kind == Kind::Info,
                Filter::All => true,
            };
            if !keep {
                continue;
            }
            let who = match &e.triage.who {
                Some(Who::Me) => json!("me"),
                Some(Who::Org) => json!("org"),
                Some(Who::Person(p)) => json!(p),
                None => Value::Null,
            };
            let sort = format!("{}{}", e.triage.due.clone().unwrap_or_else(|| "9999".into()), e.at);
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
    let q = with(state, &c, |v| {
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

/// A short line of the triage, for the person reading a proposal.
pub fn line(t: &Triage) -> String {
    let who = match &t.who {
        Some(Who::Me) => " by you".to_owned(),
        Some(Who::Org) => " by the organisation".to_owned(),
        Some(Who::Person(p)) => format!(" by {p}"),
        None => String::new(),
    };
    let kind = match t.kind {
        Kind::Action => "action",
        Kind::Info => "info",
        Kind::Noise => "noise",
    };
    let todo = t.todo.as_deref().map(|x| format!(": {x}")).unwrap_or_default();
    let due = t.due.as_deref().map(|d| format!(" (due {d})")).unwrap_or_default();
    format!("{kind}{who}{todo}{due}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_says_what_is_to_be_done_by_whom() {
        let t = parse("sample Proposal for the bank\nKIND: action\nWHO: me\nTODO: 提案書をレビューして返信\nDUE: 2026-12-10").unwrap();
        assert!(t.mine());
        assert_eq!(t.todo.as_deref(), Some("提案書をレビューして返信"));
        assert_eq!(t.due.as_deref(), Some("2026-12-10"));
        let t = parse("x\n- **KIND**: 要対応\n- WHO：田中（営業担当）\nDUE: by 2026-01-05 noon").unwrap();
        assert_eq!(t.who, Some(Who::Person("田中（営業担当）".into())));
        assert_eq!(t.due.as_deref(), Some("2026-01-05"));
        assert!(!t.mine());
        assert_eq!(parse("x\nKIND: action\nWHO: org\nDUE: none").unwrap().who, Some(Who::Org));
        let t = parse("x\nKIND: info\nWHO: me\nTODO: none").unwrap();
        assert_eq!((t.kind, t.who, t.todo), (Kind::Info, None, None));
        assert!(parse("company-b because it is an invoice").is_none());
        assert!(is_triage_line("TODO: x") && !is_triage_line("company-b: invoice"));
    }
}
