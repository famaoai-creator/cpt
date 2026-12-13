//! What the person said about a work, for every agent that works on it or judges it: the
//! questions its launches asked the person (`ask_person`) with their answers, and the notes
//! the person wrote when deciding about it (a rework's note, the reason for more rounds, a
//! verdict's note, the reason of a move of its matter). Each with who and when.
//!
//! It is given apart from the agent's own report and marked as the person's, so that an
//! agent that judges the work can tell "nothing on record" from "not shown to me".
use crate::label::CompartmentId;
use crate::queue::{Kind, Question, State};
use crate::work::Work;
use cpt_work::said::Note;

/// The most notes and questions given (the latest): a work sent back many times still has a
/// task of bounded size, and says how many were left out.
const MOST: usize = 20;
/// The longest a note, a question or an answer is given (characters).
const CLIP: usize = 1000;

/// What was said about one work.
#[derive(Debug, Default)]
pub struct Heard {
    pub notes: Vec<Note>,
    /// The questions its launches asked the person, oldest first.
    pub questions: Vec<Question>,
}

/// Read what was said about `w` of compartment `c`: its rows and its matter's from the log,
/// the questions from the queue (`state`).
pub fn of_work(root: &std::path::Path, state: &std::path::Path, c: &CompartmentId, w: &Work) -> Result<Heard, String> {
    let index = crate::index::load(root)?;
    let matter = w.opened_by.strip_prefix("matter:");
    let matter_rows = match matter {
        Some(_) => index.matters(c.as_str())?,
        None => Vec::new(),
    };
    let said = cpt_work::said::of_work(c.as_str(), &w.id, &index.works(c.as_str())?, matter, &matter_rows);
    let tree = crate::store::tree_identity(root)?;
    let mut questions: Vec<Question> = crate::queue::all(state)?
        .into_iter()
        .filter(|q| q.in_tree(&tree) && q.kind == Kind::Answer && &q.compartment == c)
        .filter(|q| q.from.strip_prefix("run:").is_some_and(|r| said.runs.iter().any(|x| x == r)))
        .collect();
    questions.sort_by_key(|q| q.created);
    Ok(Heard { notes: said.notes, questions })
}

/// The answer of `q` as one text: its word, then its note.
pub fn answer_text(q: &Question) -> Option<String> {
    q.answer.as_ref().map(|a| format!("{} {}", a.word, a.note).trim().to_owned())
}

fn one_line(s: &str) -> String {
    cpt_client::clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), CLIP)
}

fn with(event: &str) -> &str {
    match event {
        "verdict" => "with a verdict",
        "rounds" => "giving more rounds",
        "move" => "moving its matter",
        "retract" => "withdrawing its acceptance",
        _ => event,
    }
}

/// The lines of one question: what was asked, and what became of it.
fn question_lines(q: &Question) -> String {
    let asked = crate::clock::rfc3339(q.created);
    let options = if q.options.is_empty() { String::new() } else { format!(" (options: {})", q.options.join(", ")) };
    let mut t = format!("- {} asked {asked}{options}: {}\n", q.id, one_line(&q.title));
    match (&q.answer, q.state) {
        (Some(a), State::Answered) => {
            let via = if a.via.is_empty() { String::new() } else { format!(" via {}", a.via) };
            t.push_str(&format!("  answered {} by {}{via}: {}\n", crate::clock::rfc3339(a.at), a.by, one_line(&answer_text(q).unwrap_or_default())));
        }
        (_, State::Open) => t.push_str("  not answered yet\n"),
        (a, _) => t.push_str(&format!("  closed without an answer{}\n", a.as_ref().map(|a| format!(" ({})", one_line(&a.note))).unwrap_or_default())),
    }
    t
}

/// The latest `MOST` of `v`, and how many were left out.
fn latest<T>(v: &[T]) -> (&[T], usize) {
    let skip = v.len().saturating_sub(MOST);
    (&v[skip..], skip)
}

impl Heard {
    /// The text an agent is given, under a heading that marks it as the person's.
    pub fn text(&self, id: &str) -> String {
        if self.notes.is_empty() && self.questions.is_empty() {
            return format!("On record for work {id}: no question was asked of the person about it, and the person wrote no note on it.\n");
        }
        let mut t = format!("On record for work {id} (from cpt, not from an agent's report):\n");
        if !self.notes.is_empty() {
            let (notes, left) = latest(&self.notes);
            t.push_str("What the person wrote when deciding about it (the person's words):\n");
            if left > 0 {
                t.push_str(&format!("  ({left} earlier notes left out)\n"));
            }
            for n in notes {
                t.push_str(&format!("- {} {}, {}: {}\n", n.at, n.by, with(&n.event), one_line(&n.note)));
            }
        }
        if !self.questions.is_empty() {
            let (qs, left) = latest(&self.questions);
            t.push_str("Questions its agents asked the person, and the answers (the question is the agent's words, the answer the answerer's):\n");
            if left > 0 {
                t.push_str(&format!("  ({left} earlier questions left out)\n"));
            }
            for q in qs {
                t.push_str(&question_lines(q));
            }
        }
        t
    }
}

/// [`Heard::text`] for `w`, read now. When it cannot be read, that is said: an agent is not
/// told there is nothing when cpt does not know.
pub fn told(root: &std::path::Path, state: &std::path::Path, c: &CompartmentId, w: &Work) -> String {
    match of_work(root, state, c, w) {
        Ok(h) => h.text(&w.id),
        Err(e) => format!("cpt could not read what the person said about work {} ({e}): do not take it that nothing was said.\n", w.id),
    }
}

/// What the person said about the works of matter `matter` of `c`: for the keys that judge
/// a write the matter asks for.
pub fn of_matter(root: &std::path::Path, state: &std::path::Path, c: &CompartmentId, matter: &str) -> String {
    let opened_by = format!("matter:{matter}");
    match crate::work::load(root, c) {
        Ok(works) => {
            let t: String = works.values().filter(|w| w.opened_by == opened_by).map(|w| told(root, state, c, w)).collect();
            if t.is_empty() {
                format!("Matter {matter} opened no work: nothing was asked of the person or written by the person about one.\n")
            } else {
                t
            }
        }
        Err(e) => format!("cpt could not read the works of matter {matter} ({e}): do not take it that nothing was said.\n"),
    }
}
