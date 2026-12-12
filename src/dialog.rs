//! How a program built on cpt talks with the person: `cpt dialog`, the contract `cpt.dialog/1`.
//!
//! **The core is small.** cpt has one place where the person answers: the terminal, and one
//! place where questions wait: the person's queue ([`crate::queue`]). An extension's
//! question is a question of that queue (`from = "ext:<name>"`), so it is reminded, posted
//! on the compartment's channel and kept like every other one. Only an explicit
//! answer rule naming this extension can delegate its queued text questions.
//!
//! **Four kinds.** `confirm` (yes / no), `choose` (one of its options), `text` (free
//! words), `inform` (nothing to answer). A program that wants more (a form, a wizard) asks
//! one question after another.
//!
//! **Asked at the terminal, or queued.** When the program runs at the person's terminal
//! (its standard input is one, and the request is given as `--in <file>`), cpt asks there
//! and answers at once. Otherwise the question waits in the queue (`status: "queued"`), and
//! the program asks for it again later (`op: "status"`).
//!
//! **Surfaces are the extension point.** A surface (a TUI, a web page, a chat bot) shows
//! the person's questions and brings back answers: `op: "pending"` and `op: "answer"`. It
//! is an extension registered with `[cpt] surface = true` in `<config>/ext/<name>.toml`, and
//! it only carries: it sees and answers extensions' questions of the scopes it is
//! registered for, never cpt's decisions (accept, send, dispatch, promote: those keep
//! their own ways), never a question that holds another compartment's information (`carries`,
//! shown as waiting only) or that the asker made the person's own (`person_only`: answered
//! at the terminal). Every answer names where it came from (`via: "ext:<surface>"`).

use crate::queue::{self, Kind, Question, State};
use crate::store::{self, Registered};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema: String,
    pub op: String,
    pub ext: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub person_only: bool,
    #[serde(default)]
    pub carries: bool,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub word: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub reference: Option<String>,
}

pub const OPS: &[&str] = &["ask", "inform", "status", "pending", "answer"];

fn from_of(ext: &str) -> String {
    format!("ext:{ext}")
}

/// The question's options, as the kind says.
fn options_of(kind: &str, given: &[String]) -> Result<Vec<String>, String> {
    let norm: Vec<String> = given.iter().map(|o| o.trim().to_lowercase()).collect();
    match kind {
        "confirm" if given.is_empty() => Ok(vec!["yes".into(), "no".into()]),
        "confirm" => Err("a confirm question has its options: yes, no".into()),
        "text" | "inform" if given.is_empty() => Ok(Vec::new()),
        "text" | "inform" => Err(format!("a {kind} question has no options")),
        "choose" => {
            if norm.len() < 2 || norm.len() > 20 {
                return Err("a choose question has 2 to 20 options".into());
            }
            for (i, o) in norm.iter().enumerate() {
                if o.is_empty() || o.chars().count() > 64 || o.contains(char::is_whitespace) {
                    return Err(format!("option {o:?}: one word of 1 to 64 characters"));
                }
                if norm[..i].contains(o) {
                    return Err(format!("option {o:?} is given twice"));
                }
            }
            Ok(norm)
        }
        other => Err(format!("unknown kind {other:?}: confirm, choose, text (or op inform)")),
    }
}

/// Put an extension's question in the person's queue.
pub fn put(root: &Path, state: &Path, reg: &Registered, r: &Request, now: i64) -> Result<Question, crate::CptError> {
    let scope = r.scope.as_deref().ok_or("a question needs its scope: the compartment it is about, or \"operator\"")?;
    store::scope_ok(reg, scope, root)?;
    let kind = if r.op == "inform" { "inform" } else { r.kind.as_deref().ok_or("ask needs kind: confirm, choose or text")? };
    let options = options_of(kind, &r.options)?;
    let prompt = r.prompt.as_deref().ok_or("a question needs its prompt")?;
    let c = crate::label::CompartmentId::new(scope)?;
    let k = if kind == "inform" { Kind::Inform } else { Kind::Answer };
    // Every question is its tree's (the queue is the machine's); a reference also makes a
    // retry find the question it asked before.
    let tree = store::tree_identity(root)?;
    let (subject, reuse) = match r.reference.as_deref() {
        Some(reference) => {
            if !crate::name::reference_ok(reference) {
                return Err("dialog reference must contain 1 to 128 identifier characters".to_owned().into());
            }
            (format!("dialog:{tree}:{reference}"), true)
        }
        None => (format!("dialog:{tree}"), false),
    };
    let id = queue::put_referenced(state, &c, k, prompt, &options, &from_of(&reg.name), r.carries, r.person_only, now, Some(&subject), reuse)?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt dialog", "access": "queue", "allowed": true, "event": "asked", "question": id, "compartment": scope,
                 "ext": reg.name, "kind": kind, "person_only": r.person_only, "carries": r.carries }),
    )?;
    queue::get(state, &id)
}

use store::tree_identity;

/// Whether question `q` was asked in the tree `tree` (a question without one is no tree's).
fn in_tree(tree: &str, q: &Question) -> bool {
    q.subject.strip_prefix("dialog:").is_some_and(|rest| rest.split(':').next() == Some(tree))
}

/// What a question's answer says, for the program that asked.
pub fn view(q: &Question) -> Value {
    let status = match q.state {
        State::Open => "queued",
        State::Answered => "answered",
        State::Closed => "closed",
    };
    let value = q.answer.as_ref().map(|a| if q.options.is_empty() { json!(a.note) } else { json!(a.word) });
    json!({ "id": q.id, "status": status, "scope": q.compartment, "kind": kind_of(q), "value": value, "answer": q.answer })
}

/// An extension's own question.
pub fn own(root: &Path, state: &Path, reg: &Registered, id: &str) -> Result<Question, crate::CptError> {
    let q = queue::get(state, id)?;
    if q.from != from_of(&reg.name) || !in_tree(&tree_identity(root)?, &q) {
        return Err(crate::CptError::not_found(format!("no question {id} of extension '{}'", reg.name)));
    }
    store::scope_ok(reg, q.compartment.as_str(), root)?;
    Ok(q)
}

/// An extension must still own this open question in this tree and have an
/// accepted registration when its answer is requested and when it is returned.
pub fn delegated_text_registration(root: &Path, state: &Path, config: &Path, q: &Question) -> Option<String> {
    let ext = q.from.strip_prefix("ext:")?;
    if q.compartment.as_str() == store::OPERATOR {
        return None;
    }
    let reg = store::registered(config, ext).ok()?;
    crate::ext::registration_accepted(state, &reg, false).ok()?;
    let now = own(root, state, &reg, &q.id).ok()?;
    (now.state == State::Open
        && now.subject == q.subject
        && now.compartment == q.compartment
        && now.title == q.title
        && now.kind == Kind::Answer
        && now.options.is_empty()
        && !now.person_only
        && !now.carries)
        .then_some(reg.sha256)
}

fn surface(reg: &Registered) -> Result<(), crate::CptError> {
    if reg.surface {
        Ok(())
    } else {
        Err(crate::CptError::refused(format!("extension '{}' is not a surface: the person sets [cpt] surface = true in {}", reg.name, reg.file.display())))
    }
}

fn shown_to(reg: &Registered, q: &Question) -> bool {
    q.from.starts_with("ext:") && reg.scopes.iter().any(|s| s == q.compartment.as_str() || (s == "*" && q.compartment.as_str() != store::OPERATOR))
}

fn kind_of(q: &Question) -> &'static str {
    if q.kind == Kind::Inform {
        "inform"
    } else if q.options.is_empty() {
        "text"
    } else if q.options == ["yes", "no"] {
        "confirm"
    } else {
        "choose"
    }
}

/// The questions a surface shows: extensions' open questions of its scopes.
pub fn pending(root: &Path, state: &Path, reg: &Registered) -> Result<Vec<Value>, crate::CptError> {
    surface(reg)?;
    let tree = tree_identity(root)?;
    let mut out = Vec::new();
    for q in queue::all(state)?.into_iter().filter(|q| q.state == State::Open && shown_to(reg, q) && in_tree(&tree, q)) {
        let answerable = !q.carries && !q.person_only && q.kind != Kind::Inform;
        // Another compartment's information is not shown: only that something waits.
        let prompt = if q.carries { Value::Null } else { json!(q.title) };
        out.push(json!({ "id": q.id, "scope": q.compartment, "from": q.from, "kind": kind_of(&q),
                         "prompt": prompt, "options": q.options, "answerable": answerable, "person_only": q.person_only, "carries": q.carries, "created": q.created }));
    }
    Ok(out)
}

/// A surface brings back the person's answer.
#[allow(clippy::too_many_arguments)]
pub fn answer(root: &Path, state: &Path, config: &Path, reg: &Registered, id: &str, word: &str, note: &str, now: i64) -> Result<Value, crate::CptError> {
    surface(reg)?;
    let q = queue::get(state, id)?;
    if !shown_to(reg, &q) || !in_tree(&tree_identity(root)?, &q) || q.kind == Kind::Inform {
        return Err(crate::CptError::refused(format!("{id} is not a question surface '{}' may answer (cpt's decisions are answered where they are; a surface answers extensions' questions of its scopes)", reg.name)));
    }
    let (word, note) = if q.options.is_empty() && q.kind == Kind::Answer { ("", format!("{word} {note}").trim().to_owned()) } else { (word, note.to_owned()) };
    queue::answer(root, state, config, id, word, &note, &format!("person via {}", reg.name), &from_of(&reg.name), now)?;
    Ok(view(&queue::get(state, id)?))
}

/// Ask question `q` of the person at this terminal (`input`, `out`): their answer, or
/// `None` when they gave none (the question stays queued).
#[allow(clippy::too_many_arguments)]
pub fn at_terminal(
    root: &Path,
    state: &Path,
    config: &Path,
    q: &Question,
    by: &str,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    now: i64,
) -> Result<Option<Value>, String> {
    if q.state != State::Open {
        return Ok(Some(view(q)));
    }
    let _ = writeln!(out, "[{}] {}", q.from.trim_start_matches("ext:"), q.title);
    if q.kind == Kind::Inform {
        queue::answer(root, state, config, &q.id, "", "", by, "terminal", now)?;
        return Ok(Some(view(&queue::get(state, &q.id)?)));
    }
    for _ in 0..3 {
        if q.options.is_empty() {
            let _ = write!(out, "> ");
        } else {
            let _ = write!(out, "({}) > ", q.options.join(" / "));
        }
        let _ = out.flush();
        let mut line = String::new();
        if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(None);
        }
        let line = line.trim();
        let (word, note) = if q.options.is_empty() {
            if line.is_empty() {
                continue;
            }
            ("", line.to_owned())
        } else {
            let w = line.to_lowercase();
            if !q.options.contains(&w) {
                let _ = writeln!(out, "one of: {}", q.options.join(", "));
                continue;
            }
            (line, String::new())
        };
        queue::answer(root, state, config, &q.id, word, &note, by, "terminal", now)?;
        return Ok(Some(view(&queue::get(state, &q.id)?)));
    }
    Ok(None)
}
