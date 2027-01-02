//! How a program built on cpt talks with the person: `cpt dialog`, the contract `cpt.dialog/1`.
//!
//! **The core is small.** cpt has one place where the person answers: the terminal, and one
//! place where questions wait: the person's queue ([`crate::queue`]). An extension's
//! question is a question of that queue (`from = "ext:<name>"`), so it is reminded, posted
//! on the compartment's channel and kept like every other one. Only an explicit
//! answer rule naming this extension can delegate its queued questions; its `confirm` and
//! `choose` ones, only one that also names choices (`what = ["choice"]`).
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
//! shown as waiting only) or that the asker kept for the operator (`person_only`: answered
//! at the terminal, or by a rule that names reserved questions, `what = ["reserved"]`; an
//! asker that must have the operator's own word checks `via: "terminal"`). Every answer names where it came from (`via: "ext:<surface>"`).

use crate::queue::{self, Kind, Question, State};
use crate::store::{self, Registered};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;

use cpt_services::dialog::{in_tree, options_of, surface_item};
pub use cpt_services::dialog::{view, Request, OPS};
fn from_of(ext: &str) -> String {
    format!("ext:{ext}")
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
    let id = queue::put_referenced(Some(root), state, &c, k, prompt, &options, &from_of(&reg.name), r.carries, r.person_only, now, Some(&subject), reuse)?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt dialog", "access": "queue", "allowed": true, "event": "asked", "question": id, "compartment": scope,
                 "ext": reg.name, "kind": kind, "person_only": r.person_only, "carries": r.carries }),
    )?;
    queue::get(state, &id)
}

use store::tree_identity;

/// An extension's own question.
pub fn own(root: &Path, state: &Path, reg: &Registered, id: &str) -> Result<Question, crate::CptError> {
    let q = queue::get(state, id)?;
    if q.from != from_of(&reg.name) || !in_tree(&tree_identity(root)?, &q) {
        return Err(crate::CptError::not_found(format!("no question {id} of extension '{}'", reg.name)));
    }
    store::scope_ok(reg, q.compartment.as_str(), root)?;
    Ok(q)
}

pub(crate) fn registration(root: &Path, state: &Path, config: &Path, q: &Question) -> Option<String> {
    let ext = q.from.strip_prefix("ext:")?;
    if q.compartment.as_str() == store::OPERATOR {
        return None;
    }
    let reg = store::registered(config, ext).ok()?;
    crate::ext::registration_accepted(state, &reg, false).ok()?;
    store::scope_ok(&reg, q.compartment.as_str(), root).ok()?;
    Some(reg.sha256)
}

/// Recheck ownership and the accepted manifest for an unattended operation.
pub(crate) fn accepted_question(root: &Path, state: &Path, config: &Path, q: &Question) -> Option<String> {
    let hash = registration(root, state, config, q)?;
    let now = queue::get(state, &q.id).ok()?;
    (now.from == q.from
        && now.in_tree(&tree_identity(root).ok()?)
        && now.state == State::Open
        && now.reply_scope() == q.reply_scope()
        && now.kind == q.kind
        && now.options == q.options
        && now.subject == q.subject
        && now.compartment == q.compartment
        && now.title == q.title)
        .then_some(hash)
}

pub fn delegated_registration(root: &Path, state: &Path, config: &Path, q: &Question) -> Option<String> {
    if !q.answer_candidate() {
        return None;
    }
    accepted_question(root, state, config, q)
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

/// The questions a surface shows: extensions' open questions of its scopes.
pub fn pending(root: &Path, state: &Path, reg: &Registered) -> Result<Vec<Value>, crate::CptError> {
    surface(reg)?;
    let tree = tree_identity(root)?;
    let mut out = Vec::new();
    for q in queue::all(state)?.into_iter().filter(|q| q.state == State::Open && shown_to(reg, q) && in_tree(&tree, q)) {
        out.push(surface_item(&q));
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
    queue::answer(root, state, config, id, word, note, &cpt_core::actor::Actor::Surface(&reg.name).to_string(), &from_of(&reg.name), now)?;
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
    let _ = writeln!(out, "[{}] {}", q.from.trim_start_matches("ext:"), q.title.at_terminal(queue::Terminal::person()));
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
