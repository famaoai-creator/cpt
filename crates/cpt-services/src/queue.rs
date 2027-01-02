//! Queue snapshots. Callers supply pending decisions and per-compartment retention.
mod decision;
pub use cpt_core::carried::{Carried, Terminal};
pub use decision::{AgendaAction, Decision};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What a question or its answer says: its own compartment's text, or text that carries
/// another compartment's information ([`Carried`]: only the terminal shows it, and a receiver
/// reads it only once recorded as having read where it came from). Neither can be serialized
/// or formatted:
///
/// ```compile_fail
/// let said = cpt_services::queue::Said::new("what company-c said", true);
/// let _ = serde_json::to_string(&said);
/// ```
///
/// ```compile_fail
/// let carried = cpt_services::queue::Carried::new("what company-c said");
/// let _ = serde_json::to_string(&carried);
/// ```
///
/// ```compile_fail
/// let said = cpt_services::queue::Said::new("what company-c said", true);
/// let _ = format!("{}", said);
/// ```
///
/// ```
/// use cpt_services::queue::{Said, Terminal};
/// let said = Said::new("what company-c said", true);
/// assert_eq!((said.own(), said.at_terminal(Terminal::person())), (None, "what company-c said"));
/// let _ = serde_json::to_string(&said.at_terminal(Terminal::person()));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Own(String),
    Carried(Carried),
}

impl Said {
    /// `text`, as carried when `carries` says so.
    pub fn new(text: impl Into<String>, carries: bool) -> Self {
        if carries {
            Said::Carried(Carried::new(text))
        } else {
            Said::Own(text.into())
        }
    }

    /// The text when it carries nothing of another compartment.
    pub fn own(&self) -> Option<&str> {
        match self {
            Said::Own(t) => Some(t),
            Said::Carried(_) => None,
        }
    }

    /// The text at the person's terminal, whatever it carries.
    pub fn at_terminal(&self, t: Terminal) -> &str {
        match self {
            Said::Own(s) => s,
            Said::Carried(c) => c.at_terminal(t),
        }
    }

    /// The text between `before` and `after`, trimmed; carried when this is.
    pub fn framed(&self, before: &str, after: &str) -> Said {
        match self {
            Said::Own(s) => Said::Own(format!("{before}{s}{after}").trim().to_owned()),
            Said::Carried(c) => Said::Carried(c.framed(before, after)),
        }
    }

    /// For the queue's own file only.
    fn kept(&self) -> &str {
        match self {
            Said::Own(s) => s,
            Said::Carried(c) => c.kept(),
        }
    }
}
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

/// An answer; its note carries what its question carries. Kept as [`StoredAnswer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub word: String,
    pub note: Said,
    pub by: String,
    /// `terminal`, or `<compartment>/<channel>`.
    pub via: String,
    pub at: i64,
}

/// An answer as the queue's file keeps it (and as the person's terminal shows it).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAnswer {
    pub word: String,
    #[serde(default)]
    pub note: String,
    pub by: String,
    pub via: String,
    pub at: i64,
}

impl StoredAnswer {
    fn of(a: &Answer) -> Self {
        StoredAnswer { word: a.word.clone(), note: a.note.kept().to_owned(), by: a.by.clone(), via: a.via.clone(), at: a.at }
    }

    fn said(self, carries: bool) -> Answer {
        Answer { word: self.word, note: Said::new(self.note, carries), by: self.by, via: self.via, at: self.at }
    }

    /// The answer as the person's terminal shows it.
    pub fn at_terminal(a: &Answer, _: Terminal) -> Self {
        Self::of(a)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Posted {
    pub channel: String,
    pub place: String,
    /// The posted message's id: replies in its thread are answers.
    pub id: String,
    /// The last reply read.
    #[serde(default)]
    pub read: Option<String>,
}

/// A question. It is not `Serialize`: its title and answer may carry another compartment's
/// information. The queue's file keeps it as [`Stored`]; the terminal shows it with
/// [`Question::at_terminal`].
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(from = "Stored<C>", bound(deserialize = "C: Deserialize<'de>"))]
pub struct Question<C> {
    pub tree: Option<String>,
    pub target_sha256: Option<String>,
    /// A claim is persisted before starting a key. An interrupted run stays claimed.
    pub answer_attempt: Option<String>,
    pub id: String,
    pub compartment: C,
    pub kind: Kind,
    /// For `decide`: the decision (accept, send, dispatch); `answer` and `inform` otherwise.
    pub decision: String,
    /// What it is about: `work:<c>:<id>`, `send:<c>:<id>`, `dispatch:<item>`, or a run.
    pub subject: String,
    /// Carried when `carries` is true, own otherwise.
    pub title: Said,
    pub options: Vec<String>,
    pub created: i64,
    pub from: String,
    pub state: State,
    pub answer: Option<Answer>,
    pub posted: Vec<Posted>,
    /// It holds (or is about) another compartment's information: it is shown, and answered,
    /// at the terminal only; a channel gets only that it waits.
    pub carries: bool,
    /// When it was last said again because it waits.
    pub reminded: Option<i64>,
    /// The operator answers it, at the terminal (an extension asked so: `cpt dialog`), or a
    /// rule that names reserved questions ([`Question::reserved`]). It may be shown elsewhere;
    /// a channel's or a surface's answer is refused.
    pub person_only: bool,
    /// The person's answer is recorded as the decision of this issue of the decisions
    /// ledger (a session asked so). Such a question is the person's only.
    pub decides: Option<Decides>,
}

/// A question as the queue's file keeps it, and as the person's terminal shows it (`cpt
/// queue`): the text in the clear. Only [`Question::at_terminal`] and the queue's own file
/// make one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stored<C> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_attempt: Option<String>,
    pub id: String,
    pub compartment: C,
    pub kind: Kind,
    pub decision: String,
    pub subject: String,
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
    pub created: i64,
    pub from: String,
    pub state: State,
    #[serde(default)]
    pub answer: Option<StoredAnswer>,
    #[serde(default)]
    pub posted: Vec<Posted>,
    #[serde(default)]
    pub carries: bool,
    #[serde(default)]
    pub reminded: Option<i64>,
    #[serde(default)]
    pub person_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decides: Option<Decides>,
}

impl<C> From<Stored<C>> for Question<C> {
    fn from(s: Stored<C>) -> Self {
        let carries = s.carries;
        Question {
            tree: s.tree,
            target_sha256: s.target_sha256,
            answer_attempt: s.answer_attempt,
            id: s.id,
            compartment: s.compartment,
            kind: s.kind,
            decision: s.decision,
            subject: s.subject,
            title: Said::new(s.title, carries),
            options: s.options,
            created: s.created,
            from: s.from,
            state: s.state,
            answer: s.answer.map(|a| a.said(carries)),
            posted: s.posted,
            carries,
            reminded: s.reminded,
            person_only: s.person_only,
            decides: s.decides,
        }
    }
}

impl<C: Clone> Question<C> {
    fn stored(&self) -> Stored<C> {
        Stored {
            tree: self.tree.clone(),
            target_sha256: self.target_sha256.clone(),
            answer_attempt: self.answer_attempt.clone(),
            id: self.id.clone(),
            compartment: self.compartment.clone(),
            kind: self.kind,
            decision: self.decision.clone(),
            subject: self.subject.clone(),
            title: self.title.kept().to_owned(),
            options: self.options.clone(),
            created: self.created,
            from: self.from.clone(),
            state: self.state,
            answer: self.answer.as_ref().map(StoredAnswer::of),
            posted: self.posted.clone(),
            carries: self.carries,
            reminded: self.reminded,
            person_only: self.person_only,
            decides: self.decides.clone(),
        }
    }

    /// The question as the person's terminal shows it (`cpt queue`): all of it.
    pub fn at_terminal(&self, _: Terminal) -> Stored<C> {
        self.stored()
    }
}

/// The issue a question decides, and what came of its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decides {
    pub case: String,
    pub issue: String,
    /// The decision that stood when it was asked (`E-0003`), which the answer replaces;
    /// `None`: none stood. One that changed since is not replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// The decision the answer was recorded as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded: Option<String>,
    /// Why the answer was recorded as no decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_decided: Option<String>,
}

impl Decides {
    /// What the person is shown before the question: which issue the answer decides, and
    /// what it replaces.
    pub fn notice(&self, title: &str) -> String {
        let replaces = match &self.replaces {
            Some(e) => format!("replaces the decision that stands ({e})"),
            None => "no decision stands yet".to_owned(),
        };
        let (case, issue) = (&self.case, &self.issue);
        format!("[Your answer is recorded as the decision of {case}/{issue} ({title}) in the decisions ledger; it {replaces}. Answer at the terminal.]")
    }

    /// What came of the answer, for the session that asked.
    pub fn outcome(&self) -> Option<String> {
        match (&self.recorded, &self.not_decided) {
            (Some(e), _) => Some(format!("recorded as decision {e} of {}/{}", self.case, self.issue)),
            (None, Some(why)) => Some(format!("{}/{} was not decided: {why}", self.case, self.issue)),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq, Clone)]
pub struct Store<C> {
    pub next: u64,
    pub questions: Vec<Question<C>>,
}

/// The queue's own file: the one place the questions are written as they are.
impl<C: Serialize + Clone> Serialize for Store<C> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct File<C> {
            next: u64,
            questions: Vec<Stored<C>>,
        }
        File { next: self.next, questions: self.questions.iter().map(Question::stored).collect() }.serialize(s)
    }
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

/// One decision that waits: (compartment, decision, subject, title, options, carries, target hash).
pub type Waiting<C> = (C, String, String, Said, Vec<String>, bool, String);

impl<C: Eq + std::hash::Hash> Store<C> {
    /// Decisions and dialog questions share one sequence in the persisted queue.
    pub fn next_id(&mut self) -> String {
        let n = self.next.max(1);
        self.next = n + 1;
        format!("q{n}")
    }

    /// Refresh pending decisions without closing unrelated dialogs.
    pub fn sync(&mut self, tree: &str, w: Vec<Waiting<C>>, keep: &HashMap<C, i64>, now: i64) {
        let mut waits = HashMap::new();
        for (c, decision, subject, _, _, carries, hash) in &w {
            waits.entry(subject.as_str()).or_insert((c, decision, *carries, hash));
        }
        for q in self.questions.iter_mut().filter(|q| q.in_tree(tree) && q.state == State::Open && q.kind == Kind::Decide) {
            if !waits.get(q.subject.as_str()).is_some_and(|&(c, decision, carries, hash)| {
                &q.compartment == c && &q.decision == decision && q.carries == carries && q.target_sha256.as_ref() == Some(hash)
            }) {
                q.state = State::Closed;
                q.answer.get_or_insert(Answer {
                    word: String::new(),
                    note: Said::new("target changed or no longer pending", q.carries),
                    by: String::new(),
                    via: String::new(),
                    at: now,
                });
            }
        }
        // What is done is kept a while, then left to the audit log.
        self.questions.retain(|q| {
            let limit = keep.get(&q.compartment).copied().unwrap_or(KEEP_DAYS * 86_400);
            !q.in_tree(tree) || q.state == State::Open || now - q.answer.as_ref().map(|a| a.at).unwrap_or(q.created) < limit
        });
        let mut open: std::collections::HashSet<String> =
            self.questions.iter().filter(|q| q.in_tree(tree) && q.state == State::Open).map(|q| q.subject.clone()).collect();
        for (c, decision, subject, title, options, carries, hash) in w {
            if !open.insert(subject.clone()) {
                // The same target still waits; what it waits for may have changed (a write's
                // keys were asked): the title says it as it is now.
                let same = |q: &&mut Question<C>| q.in_tree(tree) && q.state == State::Open && q.kind == Kind::Decide && q.subject == subject;
                if let Some(q) = self.questions.iter_mut().find(same) {
                    q.title = title;
                }
                continue;
            }
            let id = self.next_id();
            // Letting held content through is the person's, at the terminal.
            // An extension grant too: applied at the terminal, never on a channel.
            let person_only = decision == "filter" || decision == "ext";
            self.questions.push(Question {
                tree: Some(tree.to_owned()),
                target_sha256: Some(hash),
                answer_attempt: None,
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
                decides: None,
            });
        }
    }

    /// Close each open note that `ended` gives a reason for: what it told of no longer
    /// stands (a hold lifted, a loop that ran again). The reason is its answer's note, by
    /// `cpt`. The ids closed.
    pub fn end_informs(&mut self, ended: impl Fn(&Question<C>) -> Option<String>, now: i64) -> Vec<String> {
        let mut closed = Vec::new();
        for q in self.questions.iter_mut().filter(|q| q.state == State::Open && q.kind == Kind::Inform) {
            if let Some(why) = ended(q) {
                q.state = State::Closed;
                q.answer = Some(Answer { word: String::new(), note: Said::new(why, q.carries), by: "cpt".into(), via: String::new(), at: now });
                closed.push(q.id.clone());
            }
        }
        closed
    }
}

/// Minimum restrictions on a question. The host still checks the caller and policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyScope {
    Hidden,
    PersonOnly,
    Ordinary,
}

impl<C> Question<C> {
    /// Legacy dialogs already carry the tree in their reference. Never infer a
    /// decision's origin from the first process to open the shared queue.
    pub fn in_tree(&self, tree: &str) -> bool {
        match &self.tree {
            Some(t) => t == tree,
            None if self.from.starts_with("ext:") => crate::dialog::in_tree(tree, self),
            None => self.kind == Kind::Inform && self.from == "cpt loop",
        }
    }

    pub fn reply_scope(&self) -> ReplyScope {
        if self.carries {
            ReplyScope::Hidden
        } else if self.person_only || self.decides.is_some() {
            // What decides an issue is the operator's, even where nothing else kept it so.
            ReplyScope::PersonOnly
        } else {
            ReplyScope::Ordinary
        }
    }

    pub fn remote_reply(&self) -> bool {
        self.state == State::Open && self.kind != Kind::Inform && self.reply_scope() == ReplyScope::Ordinary
    }

    /// A candidate still requires an applicable answer rule and verified source; one that
    /// [`requires_choice`](Self::requires_choice), a rule that names choices; one that is
    /// [`reserved`](Self::reserved), a rule that names reserved questions.
    pub fn answer_candidate(&self) -> bool {
        (self.remote_reply() && self.kind == Kind::Answer && (self.from.starts_with("run:") || self.from.starts_with("ext:")))
            || (self.state == State::Open && self.reserved())
    }

    /// An extension's question kept for the operator that a rule may still answer, when it
    /// names reserved questions. Not one that decides an issue (the decision recorded is the
    /// operator's own), nor one of cpt's own decisions, nor one that carries another
    /// compartment's information.
    pub fn reserved(&self) -> bool {
        self.reply_scope() == ReplyScope::PersonOnly && self.kind == Kind::Answer && self.from.starts_with("ext:") && self.decides.is_none()
    }

    /// What a key's answer `body` chose, and what it wrote after it: its first line is one of
    /// the options and nothing else. Anything more on that line is no choice ("no idea" is not
    /// "no"), and the question stays the person's.
    pub fn chosen<'a>(&self, body: &'a str) -> Option<(&str, &'a str)> {
        let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
        let word = first.trim().to_lowercase();
        self.options.iter().find(|o| **o == word).map(|o| (o.as_str(), rest.trim()))
    }

    /// Options from a session are suggestions. Dialog choices and decisions require a word.
    pub fn requires_choice(&self) -> bool {
        !self.options.is_empty() && (self.kind != Kind::Answer || self.from.starts_with("ext:"))
    }

    pub fn split_reply<'a>(&self, text: &'a str) -> (&'a str, &'a str) {
        let text = text.trim();
        if self.kind == Kind::Answer && !self.requires_choice() {
            ("", text)
        } else {
            text.split_once(char::is_whitespace).map(|(w, n)| (w, n.trim())).unwrap_or((text, ""))
        }
    }

    pub fn reply_hint(&self, via_allowed: bool) -> String {
        if self.kind == Kind::Inform {
            return "Nothing to answer.".into();
        }
        if !via_allowed || !self.remote_reply() {
            return format!("Answer at the terminal: cpt queue answer {} <word>", self.id);
        }
        if self.requires_choice() {
            return format!("Reply in this thread with one word: {} (and a note after it, if you like).", self.options.join(" | "));
        }
        "Reply in this thread with your answer.".into()
    }
}

/// Why a question does not take an answer: the host reports [`Refused::Closed`] as an
/// error, [`Refused::Hidden`] and [`Refused::PersonOnly`] as refusals, [`Refused::NotAnOption`]
/// as a usage error. The text is [`Refused::message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Closed(State),
    Hidden,
    PersonOnly,
    NotAnOption,
}

impl Refused {
    pub fn message<C>(&self, q: &Question<C>) -> String {
        let id = &q.id;
        match self {
            Refused::Closed(s) => format!("{id} is {}, not open", s.word()),
            Refused::Hidden => format!("{id} is about another compartment's information: answer it at the terminal (cpt queue answer {id} <word>)"),
            Refused::PersonOnly => format!("{id} is the person's to answer: at the terminal (cpt queue answer {id} <word>)"),
            Refused::NotAnOption => format!("{id} is answered with one of: {}", q.options.join(", ")),
        }
    }
}

impl<C> Question<C> {
    /// Whether the question takes this answer from `via` (`terminal`, or a channel), and
    /// the word and note it records. The host has checked who answers and holds the lock.
    pub fn answer_gate(&self, word: &str, note: &str, via: &str) -> Result<(String, String), Refused> {
        if self.state != State::Open {
            return Err(Refused::Closed(self.state));
        }
        if via != "terminal" {
            match self.reply_scope() {
                ReplyScope::Hidden => return Err(Refused::Hidden),
                // The caller has the rule's live decision; a channel and a surface have none.
                ReplyScope::PersonOnly if self.reserved() && via.starts_with("rule:") => {}
                ReplyScope::PersonOnly => return Err(Refused::PersonOnly),
                ReplyScope::Ordinary => {}
            }
        }
        // Free text belongs in the note, including the CLI's first argument. The
        // decision word is lowercased and copied into the audit log.
        let (mut given_word, mut given_note) = (String::new(), note.to_owned());
        if self.kind == Kind::Answer && !self.requires_choice() {
            if !word.is_empty() {
                given_note = format!("{word} {note}").trim().to_owned();
            }
        } else {
            given_word = word.trim().to_lowercase();
        }
        if self.requires_choice() && !self.options.contains(&given_word) {
            return Err(Refused::NotAnOption);
        }
        Ok((given_word, given_note))
    }
}

impl<C: std::fmt::Display> Question<C> {
    pub fn channel_text(&self, via_allowed: bool) -> String {
        let title = match self.title.own() {
            Some(t) if self.reply_scope() != ReplyScope::Hidden => t,
            _ => "It is about another compartment's information, so it is shown and answered at the terminal only: cpt queue",
        };
        format!("[cpt {}] {} — {}\n{}\n{}", self.id, self.compartment, self.decision, title, self.reply_hint(via_allowed))
    }
}
