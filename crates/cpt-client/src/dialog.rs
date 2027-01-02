//! Questions to the person (`cpt.dialog/1`).
use super::{Cpt, Error};
use serde_json::{json, Value};
use std::io::IsTerminal;

/// A question to the person.
#[derive(Debug, Clone)]
pub struct Question {
    kind: &'static str,
    prompt: String,
    options: Vec<String>,
    person_only: bool,
    carries: bool,
}

impl Question {
    /// Yes or no.
    pub fn confirm(prompt: &str) -> Question {
        Question { kind: "confirm", prompt: prompt.into(), options: Vec::new(), person_only: false, carries: false }
    }
    /// One of `options` (single words).
    pub fn choose(prompt: &str, options: &[&str]) -> Question {
        Question { kind: "choose", prompt: prompt.into(), options: options.iter().map(|s| s.to_string()).collect(), person_only: false, carries: false }
    }
    /// Free words.
    pub fn text(prompt: &str) -> Question {
        Question { kind: "text", prompt: prompt.into(), options: Vec::new(), person_only: false, carries: false }
    }
    /// The operator answers it, at the terminal, or a rule of theirs that names reserved
    /// questions. One that must have the operator's own word checks [`Asked::Answered`]'s
    /// `via`: `terminal`.
    pub fn person_only(mut self) -> Question {
        self.person_only = true;
        self
    }
    /// It holds another compartment's information: shown and answered at the terminal only.
    pub fn carries(mut self) -> Question {
        self.carries = true;
        self
    }
}

/// Where a question is.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// The chosen option, or the text, from the person or a rule of theirs (`via`: `rule:<role>`).
    Answered { id: String, value: Value, via: String },
    /// It waits in the person's queue: ask [`Dialog::status`] later.
    Queued { id: String },
    /// Closed without an answer.
    Closed { id: String },
}

fn asked(v: &Value) -> Asked {
    let id = v["id"].as_str().unwrap_or_default().to_owned();
    match v["status"].as_str() {
        Some("answered") => Asked::Answered { id, value: v["value"].clone(), via: v["answer"]["via"].as_str().unwrap_or_default().to_owned() },
        Some("closed") => Asked::Closed { id },
        _ => Asked::Queued { id },
    }
}

/// A program's questions to the person.
#[derive(Debug, Clone)]
pub struct Dialog {
    cpt: Cpt,
    ext: String,
}

impl Cpt {
    /// Program `ext`'s questions to the person.
    pub fn dialog(&self, ext: &str) -> Dialog {
        Dialog { cpt: self.clone(), ext: ext.into() }
    }
}

impl Dialog {
    fn req(&self, op: &str) -> Value {
        json!({ "schema": "cpt.dialog/1", "op": op, "ext": self.ext })
    }

    fn put(&self, op: &str, scope: &str, q: &Question, reference: Option<&str>) -> Result<Asked, Error> {
        let mut r = self.req(op);
        r["scope"] = json!(scope);
        r["prompt"] = json!(q.prompt);
        if op == "ask" {
            r["kind"] = json!(q.kind);
            r["options"] = json!(q.options);
        }
        if let Some(reference) = reference {
            r["reference"] = json!(reference);
        }
        r["person_only"] = json!(q.person_only);
        r["carries"] = json!(q.carries);
        // The person is at this terminal: cpt asks there.
        let a = if std::io::stdin().is_terminal() {
            self.cpt.at_terminal(&["dialog"], &r, "cpt.dialog/1")?
        } else {
            self.cpt.send(&["dialog"], &r, "cpt.dialog/1")?
        };
        Ok(asked(&a.value))
    }

    /// Ask the person about `scope` (a compartment, or [`crate::OPERATOR`]).
    pub fn ask(&self, scope: &str, q: &Question) -> Result<Asked, Error> {
        self.put("ask", scope, q, None)
    }

    /// Tell the person something; nothing to answer.
    pub fn inform(&self, scope: &str, text: &str) -> Result<Asked, Error> {
        self.notify(scope, text, None)
    }

    /// Reuse this notice in the same tree and scope if the program retries.
    pub fn inform_once(&self, scope: &str, reference: &str, text: &str) -> Result<Asked, Error> {
        self.notify(scope, text, Some(reference))
    }

    fn notify(&self, scope: &str, text: &str, reference: Option<&str>) -> Result<Asked, Error> {
        self.put("inform", scope, &Question { kind: "inform", prompt: text.into(), options: Vec::new(), person_only: false, carries: false }, reference)
    }

    /// Where question `id` is.
    pub fn status(&self, id: &str) -> Result<Asked, Error> {
        let mut r = self.req("status");
        r["id"] = json!(id);
        Ok(asked(&self.cpt.send(&["dialog"], &r, "cpt.dialog/1")?.value))
    }

    /// For a surface: the questions it shows.
    pub fn pending(&self) -> Result<Vec<Value>, Error> {
        Ok(self.cpt.send(&["dialog"], &self.req("pending"), "cpt.dialog/1")?.value["items"].as_array().cloned().unwrap_or_default())
    }

    /// For a surface: the person's answer to `id`.
    pub fn answer(&self, id: &str, word: &str, note: &str) -> Result<Asked, Error> {
        let mut r = self.req("answer");
        r["id"] = json!(id);
        r["word"] = json!(word);
        r["note"] = json!(note);
        Ok(asked(&self.cpt.send(&["dialog"], &r, "cpt.dialog/1")?.value))
    }
}
