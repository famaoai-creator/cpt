//! Wire representation and option validation for cpt.dialog/1.
use crate::queue::{Kind, Question, State, StoredAnswer, Terminal};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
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

/// The question's options, as the kind says.
pub fn options_of(kind: &str, given: &[String]) -> Result<Vec<String>, String> {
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

/// Whether question `q` was asked in the tree `tree` (a question without one is no tree's).
pub fn in_tree<C>(tree: &str, q: &Question<C>) -> bool {
    q.subject.strip_prefix("dialog:").is_some_and(|rest| rest.split(':').next() == Some(tree))
}

/// What a question's answer says, for the program that asked (`cpt dialog`, which asks the
/// person at the terminal): the answer as the terminal shows it.
pub fn view<C: Serialize>(q: &Question<C>) -> Value {
    let status = match q.state {
        State::Open => "queued",
        State::Answered => "answered",
        State::Closed => "closed",
    };
    let answer = q.answer.as_ref().map(|a| StoredAnswer::at_terminal(a, Terminal::person()));
    let value = answer.as_ref().map(|a| if q.options.is_empty() { json!(a.note) } else { json!(a.word) });
    json!({ "id": q.id, "status": status, "scope": q.compartment, "kind": kind_of(q), "value": value, "answer": answer })
}

pub fn kind_of<C>(q: &Question<C>) -> &'static str {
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

/// Return only fields a surface may show after the host checks scope and tree.
pub fn surface_item<C: Serialize>(q: &Question<C>) -> Value {
    let hidden = q.reply_scope() == crate::queue::ReplyScope::Hidden;
    let prompt = q.title.own().filter(|_| !hidden);
    let options = if hidden { &[][..] } else { q.options.as_slice() };
    json!({ "id": q.id, "scope": q.compartment, "from": q.from, "kind": kind_of(q),
            "prompt": prompt, "options": options, "answerable": q.remote_reply(),
            "person_only": q.person_only, "carries": q.carries, "created": q.created })
}
