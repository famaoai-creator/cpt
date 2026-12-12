//! Queue snapshots. Callers supply pending decisions and per-compartment retention.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Decide,
    Answer,
    Inform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Open,
    Answered,
    /// Decided elsewhere, or no longer waiting.
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Answer {
    pub word: String,
    #[serde(default)]
    pub note: String,
    pub by: String,
    /// `terminal`, or `<compartment>/<channel>`.
    pub via: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Posted {
    pub channel: String,
    pub place: String,
    /// The posted message's id: replies in its thread are answers.
    pub id: String,
    /// The last reply read.
    #[serde(default)]
    pub read: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question<C> {
    pub id: String,
    pub compartment: C,
    pub kind: Kind,
    /// For `decide`: the decision (accept, send, dispatch); `answer` and `inform` otherwise.
    pub decision: String,
    /// What it is about: `work:<c>:<id>`, `send:<c>:<id>`, `dispatch:<item>`, or a run.
    pub subject: String,
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
    pub created: i64,
    pub from: String,
    pub state: State,
    #[serde(default)]
    pub answer: Option<Answer>,
    #[serde(default)]
    pub posted: Vec<Posted>,
    /// It holds (or is about) another compartment's information: it is shown, and answered,
    /// at the terminal only; a channel gets only that it waits.
    #[serde(default)]
    pub carries: bool,
    /// When it was last said again because it waits.
    #[serde(default)]
    pub reminded: Option<i64>,
    /// Only the person answers it, at the terminal (an extension asked so: `cpt dialog`).
    /// It may be shown elsewhere; an answer from elsewhere is refused.
    #[serde(default)]
    pub person_only: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store<C> {
    pub next: u64,
    pub questions: Vec<Question<C>>,
}

/// How long an answered or closed question is kept in the queue (the audit log keeps
/// what was answered, by whom, for good).
pub const KEEP_DAYS: i64 = 30;

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Open => "open",
            State::Answered => "answered",
            State::Closed => "closed",
        }
    }
}

/// One decision that waits: (compartment, decision, subject, title, options, carries).
pub type Waiting<C> = (C, String, String, String, Vec<String>, bool);

impl<C: Eq + std::hash::Hash> Store<C> {
    /// Decisions and dialog questions share one sequence in the persisted queue.
    pub fn next_id(&mut self) -> String {
        let n = self.next.max(1);
        self.next = n + 1;
        format!("q{n}")
    }

    /// Refresh pending decisions without closing unrelated dialogs.
    pub fn sync(&mut self, w: Vec<Waiting<C>>, keep: &HashMap<C, i64>, now: i64) {
        let mut waits = HashMap::new();
        for (_, _, subject, _, _, carries) in &w {
            waits.entry(subject.as_str()).or_insert(*carries);
        }
        for q in self.questions.iter_mut().filter(|q| q.state == State::Open && q.kind == Kind::Decide) {
            if let Some(&carries) = waits.get(q.subject.as_str()) {
                q.carries = carries;
            } else {
                q.state = State::Closed;
                q.answer.get_or_insert(Answer { word: String::new(), note: "decided elsewhere".into(), by: String::new(), via: String::new(), at: now });
            }
        }
        // What is done is kept a while, then left to the audit log.
        self.questions.retain(|q| {
            let limit = keep.get(&q.compartment).copied().unwrap_or(KEEP_DAYS * 86_400);
            q.state == State::Open || now - q.answer.as_ref().map(|a| a.at).unwrap_or(q.created) < limit
        });
        let mut open: std::collections::HashSet<String> = self.questions.iter().filter(|q| q.state == State::Open).map(|q| q.subject.clone()).collect();
        for (c, decision, subject, title, options, carries) in w {
            if !open.insert(subject.clone()) {
                continue;
            }
            let id = self.next_id();
            // Letting held content through is the person's, at the terminal.
            // An extension grant too: applied at the terminal, never on a channel.
            let person_only = decision == "filter" || decision == "ext";
            self.questions.push(Question {
                id,
                compartment: c,
                kind: Kind::Decide,
                decision,
                subject,
                title,
                options,
                created: now,
                from: "cpt".into(),
                state: State::Open,
                answer: None,
                posted: Vec::new(),
                carries,
                reminded: None,
                person_only,
            });
        }
    }
}
