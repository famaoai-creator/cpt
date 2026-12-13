//! What is on record about a work: what a person wrote when deciding about it (a verdict's
//! note, the reason for more rounds, the reason they moved its matter), and the questions its
//! sessions asked the person with the answers, each with who and when. The agent that works
//! on it next and those that judge it (its reviewer, a rule's keys) are given the same, kept
//! apart from the agent's own report, so that "nothing on record" means there is nothing.

use crate::label::CompartmentId;
use crate::queue::{self, Question, State};
use crate::work::Work;
use serde_json::Value;
use std::path::Path;

/// The most entries told; the oldest beyond it are left out, and that is said.
const ENTRIES: usize = 40;
/// The most characters of one note, question or answer.
const CHARS: usize = 1500;

/// What is on record about one work or matter: one entry per note or question, each starting
/// with its time (RFC 3339, UTC), so sorted they are oldest first.
#[derive(Debug, Default)]
pub struct Record(Vec<String>);

impl Record {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The record as an agent is told it, about `what` (`work w3`).
    pub fn text(&self, what: &str) -> String {
        if self.0.is_empty() {
            return format!("On record about {what}: nothing. No session asked the person about it, and the person wrote no note about it.\n");
        }
        let left = self.0.len().saturating_sub(ENTRIES);
        let more = if left > 0 { format!("({left} older entries left out)\n") } else { String::new() };
        format!(
            "On record about {what}, with who and when (a person's note is their own words, not an agent's report; a question is a session's):\n{more}{}\n",
            self.0[left..].join("\n")
        )
    }
}

/// The session questions of the tree's queue: read once for all the works told of.
pub fn questions(root: &Path, state: &Path) -> Result<Vec<Question>, String> {
    let tree = crate::store::tree_identity(root)?;
    Ok(queue::all(state)?.into_iter().filter(|q| q.in_tree(&tree) && q.kind == queue::Kind::Answer && q.from.starts_with("run:")).collect())
}

/// What is on record about `w`: the person's notes, the questions of the runs that worked on
/// it or reviewed it (from `qs`), and the person's moves of the matter that opened it.
pub fn of_work(root: &Path, w: &Work, qs: &[Question]) -> Result<Record, String> {
    let mut r = Record(entries(w, qs));
    if let Some(m) = w.opened_by.strip_prefix("matter:") {
        r.0.extend(moves(root, &w.compartment, m)?);
    }
    r.0.sort();
    Ok(r)
}

/// What an agent that works on `w` next is told (its task, a plan, a step, directing it): the
/// record when there is one, else nothing.
pub fn for_next_task(root: &Path, state: &Path, w: &Work) -> Result<String, String> {
    let r = of_work(root, w, &questions(root, state)?)?;
    Ok(if r.is_empty() { String::new() } else { r.text(&format!("work {}", w.id)) })
}

/// What is on record about the works matter `m` of `c` opened, and the person's moves of it:
/// for a rule's keys that judge what the matter asks for.
pub fn of_matter(root: &Path, state: &Path, c: &CompartmentId, m: &str) -> Result<Record, String> {
    let qs = questions(root, state)?;
    let opened_by = format!("matter:{m}");
    let mut r = Record::default();
    for w in crate::work::load(root, c)?.values().filter(|w| w.opened_by == opened_by) {
        r.0.extend(entries(w, &qs));
    }
    r.0.extend(moves(root, c, m)?);
    r.0.sort();
    Ok(r)
}

/// `s` on one line, cut to [`CHARS`].
fn line(s: &str) -> String {
    cpt_client::clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), CHARS)
}

fn entries(w: &Work, qs: &[Question]) -> Vec<String> {
    let id = &w.id;
    let mut out: Vec<String> = w.said.iter().map(|s| format!("- {} {} ({} of work {id}): {}", s.at, s.by, s.event, line(&s.note))).collect();
    for q in qs.iter().filter(|q| q.from.strip_prefix("run:").is_some_and(|r| w.runs.iter().any(|x| x == r))) {
        let asked = format!("- {} {} asked the person ({}, work {id}): {}", crate::clock::rfc3339(q.created), q.from, q.id, line(&q.title));
        let answer = match (&q.answer, queue::answer_text(q)) {
            (Some(a), Some(text)) if q.state == State::Answered => {
                format!("answered {} by {} via {}: {}", crate::clock::rfc3339(a.at), a.by, a.via, line(&text))
            }
            (Some(_), None) => "answered; whether it decided its issue is not recorded yet".to_owned(),
            _ if q.state == State::Open => "not answered yet".to_owned(),
            _ => "closed without an answer".to_owned(),
        };
        out.push(format!("{asked}\n  {answer}"));
    }
    out
}

/// The person's moves of matter `m` of `c` that gave a reason.
fn moves(root: &Path, c: &CompartmentId, m: &str) -> Result<Vec<String>, String> {
    let rows = crate::index::load(root)?.matters(c.as_str())?;
    let by_person = |l: &&Value| l["matter"] == m && l["event"] == "move" && l["by"].as_str().is_some_and(|b| b.starts_with("person:"));
    Ok(rows
        .iter()
        .filter(by_person)
        .filter_map(|l| {
            let reason = l["reason"].as_str().filter(|r| !r.trim().is_empty())?;
            let (at, by, to) = (l["time"].as_str().unwrap_or_default(), l["by"].as_str()?, l["to"].as_str().unwrap_or_default());
            Some(format!("- {at} {by} (moved matter {m} to {to}): {}", line(reason)))
        })
        .collect())
}
