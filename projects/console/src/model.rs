//! What a panel shows, in one shape for every face: `cpt.panel/1`. Built-in panels make it
//! from cpt's answers; an extension panel (a program) writes it. A face draws it: the GUI
//! as HTML (a view type may come from a registered view script), the text views as text.
//!
//! ```json
//! { "schema": "cpt.panel/1", "title": "CRM", "badge": 3,
//!   "view": { "type": "table",
//!             "columns": [{ "key": "name", "label": "Name" }, { "key": "due", "label": "Due", "kind": "time" }],
//!             "rows": [{ "key": "a1", "cells": { "name": "Acme", "due": "2026-12-20" }, "tone": "warn",
//!                        "actions": [{ "kind": "copy", "label": "Copy", "text": "a1" }] }] } }
//! ```

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SCHEMA: &str = "cpt.panel/1";

/// How a row or a tile reads at a glance.
pub const TONES: &[&str] = &["ok", "warn", "bad", "info", "muted"];
/// How a column's cells are shown. `ratio` is a share of a limit (the higher, the worse);
/// `rate` is a share the row judges: its bar takes the row's warn or bad tone, else none.
/// `money` is an amount shown to the cent; null is an amount not known, never zero.
pub const KINDS: &[&str] = &["text", "badge", "time", "number", "ratio", "rate", "money", "code", "tokens"];
/// The most days an [`Explore`] chart covers.
pub const MAX_DAYS: i64 = 366;
/// View types the console draws itself.
pub const VIEWS: &[&str] = &["table", "tiles", "list", "timeline", "calendar", "board", "text", "error", "a2ui"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    #[serde(default = "schema")]
    pub schema: String,
    pub title: String,
    /// A number shown beside the title (what waits, what is open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<u64>,
    /// What the panel is about, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub view: View,
    /// What the person may do from the panel's head (raise an issue, accept the files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
}

fn schema() -> String {
    SCHEMA.into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum View {
    Table {
        columns: Vec<Column>,
        rows: Vec<Row>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
        /// What the rows add up to, with charts that narrow them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explore: Option<Box<Explore>>,
    },
    Tiles {
        tiles: Vec<Tile>,
    },
    List {
        items: Vec<Item>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
    },
    Timeline {
        events: Vec<Event>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
    },
    /// Things at a time, shown by day (a month, a week, or a list of days ahead).
    Calendar {
        entries: Vec<Entry>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
    },
    /// Cards in lanes, side by side (threads by state: queued, running, reported, stopped).
    Board {
        lanes: Vec<Lane>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
    },
    Text {
        text: String,
    },
    Error {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
    },
    /// Kyberion's A2UI components (`kyberion-base` catalog, flat list, children by id),
    /// drawn by the GUI's kit. An action `{"id": "cpt.action", "payload": {"index": n}}`
    /// runs the panel's `actions[n]`; other actions do nothing. `text` is what text faces
    /// show instead.
    A2ui {
        components: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A type a registered view script draws (`[[view]]` in ext/console.toml): its data as
    /// given. Faces without that script show the data as text.
    #[serde(untagged)]
    Custom(Map<String, Value>),
}

/// The built-in views without the fallback, to tell why one did not read.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[allow(dead_code)]
enum Strict {
    Table { columns: Vec<Column>, rows: Vec<Row> },
    Tiles { tiles: Vec<Tile> },
    List { items: Vec<Item> },
    Timeline { events: Vec<Event> },
    Calendar { entries: Vec<Entry> },
    Board { lanes: Vec<Lane> },
    Text { text: String },
    Error { message: String },
    A2ui { components: Vec<Value> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub key: String,
    pub label: String,
    #[serde(default = "text", skip_serializing_if = "is_text")]
    pub kind: String,
}
fn text() -> String {
    "text".into()
}
fn is_text(s: &String) -> bool {
    s == "text"
}

/// A table read from its sums: a face that draws charts adds up `measure` over the rows by
/// day, by size and by each of `groups`, and a press on a part keeps only its rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Explore {
    /// The conclusion, in a sentence.
    pub lead: String,
    /// What the sum leaves out, and what else to know before trusting it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The column summed. A row whose cell is not a number counts as unknown, not as zero.
    pub measure: String,
    /// The currency (`USD`) of a `money` measure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Days>,
    /// The columns the sum is broken down by, the first shown first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}

/// The column with each row's day (`YYYY-MM-DD`) and the days the chart covers, both ends in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Days {
    pub key: String,
    pub since: String,
    pub until: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub key: String,
    pub cells: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    /// The compartment it belongs to, for the console's compartment filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// What the drawer shows when the row is opened.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub label: String,
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Where a click goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub go: Option<Action>,
    /// The panel it counts, when that panel is on the same page: a click moves to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub time: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

/// A lane of a board: its cards are items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub key: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default)]
    pub items: Vec<Item>,
}

/// One thing on a calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub key: String,
    /// `YYYY-MM-DD` (the whole day) or a time with its zone (RFC 3339).
    pub start: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<String>,
    /// Not on the calendar yet: a proposal a person accepts or declines (drawn dashed).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

/// Why a human decision is needed, what it targets, and what happens when chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionBrief {
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact: Option<String>,
}

/// What a person may do from the console. The console checks every one before it runs:
/// cpt's own decisions are never answered here (they go to the terminal), and only these
/// kinds exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Action {
    /// Answer an extension's question (`cpt dialog`, as the registered surface).
    Answer {
        label: String,
        id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<String>,
        /// A free-text answer.
        #[serde(default)]
        text: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brief: Option<DecisionBrief>,
    },
    /// Open a terminal in a compartment's folder and run a person's command there (the person
    /// answers cpt in that terminal).
    Terminal {
        label: String,
        argv: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compartment: Option<String>,
    },
    /// A cpt command a program may run (stop a session, hold): asked for its reason first.
    Cpt {
        label: String,
        argv: Vec<String>,
        /// The question asked before (the reason), appended as text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ask: Option<String>,
        /// Asked to confirm first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brief: Option<DecisionBrief>,
    },
    /// Go to a layout, with a compartment or a filter.
    Go {
        label: String,
        layout: String,
        #[serde(default, skip_serializing_if = "Map::is_empty")]
        filter: Map<String, Value>,
    },
    /// Run one of the face's own commands (`config::COMMANDS`: `kits`, `request`, `triage`,
    /// `settings <section>`): the same a key may be bound to.
    Open { label: String, command: String },
    /// Propose a rule for `decision` in `compartment`, in the shadow: it only records.
    /// Proposed (`cpt autonomy propose`) and applied as the person's answer in one step.
    Rule { label: String, decision: String, compartment: String, why: String, confirm: String },
    /// Copy text (an id, a command) for the person.
    Copy { label: String, text: String },
    /// Open the review of a Work's artifact (the face's own page; saving a round is checked
    /// again by the console, `crate::review`).
    Review { label: String, compartment: String, work: String },
    /// One of a program panel's own actions (`[[panel]]` with a `command`): the console asks
    /// the panel again, runs it only if the panel offers this action now, and sends the
    /// program `{"action": {"name", "input"}}` with the fields the action declared. What it
    /// may do is what the program may do (the person accepted it, pinned).
    Program {
        label: String,
        /// The extension panel (`ext:<panel>` without `ext:`).
        panel: String,
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<Field>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brief: Option<DecisionBrief>,
    },
    /// One of the person's commands (`cpt queue answer`, `cpt work review`, `cpt ext accept`,
    /// `cpt decisions decide`, ...), run as the person through the console's grant. The
    /// form's fields become the command's flags (or its last words); which commands and
    /// flags there are is the console's list, not the action's.
    Person {
        label: String,
        argv: Vec<String>,
        /// The compartment's folder it runs in (else the tree's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compartment: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<Field>,
        /// Shown before it runs (what it does).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
        /// ok | warn | bad: how the button looks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brief: Option<DecisionBrief>,
    },
}

impl Action {
    /// Attach a decision brief to actions that prompt the person.
    pub fn with_brief(mut self, b: DecisionBrief) -> Self {
        match &mut self {
            Action::Answer { brief, .. } | Action::Cpt { brief, .. } | Action::Program { brief, .. } | Action::Person { brief, .. } => *brief = Some(b),
            Action::Terminal { .. } | Action::Go { .. } | Action::Open { .. } | Action::Rule { .. } | Action::Copy { .. } | Action::Review { .. } => {}
        }
        self
    }
}

/// A field of a person's command's form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub label: String,
    /// text | textarea | choice | date | time | datetime (a date, and a time with the
    /// face's zone when one is given)
    #[serde(default = "text")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default)]
    pub required: bool,
    /// The flag it gives (`--value`); none: the command's next word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<String>,
    /// Given more than once (`--evidence a --evidence b`): one per line.
    #[serde(default)]
    pub multi: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Field {
    pub fn new(name: &str, label: &str, kind: &str) -> Field {
        Field { name: name.into(), label: label.into(), kind: kind.into(), options: vec![], required: false, flag: None, multi: false, value: None, hint: None }
    }
    pub fn flag(mut self, f: &str) -> Field {
        self.flag = Some(f.into());
        self
    }
    pub fn required(mut self) -> Field {
        self.required = true;
        self
    }
    pub fn options(mut self, o: &[&str]) -> Field {
        self.options = o.iter().map(|x| x.to_string()).collect();
        self
    }
    pub fn value(mut self, v: impl Into<String>) -> Field {
        self.value = Some(v.into());
        self
    }
    pub fn multi(mut self) -> Field {
        self.multi = true;
        self
    }
    pub fn hint(mut self, h: impl Into<String>) -> Field {
        self.hint = Some(h.into());
        self
    }
}

impl Panel {
    pub fn error(title: &str, message: impl Into<String>, hint: Option<String>) -> Panel {
        Panel { schema: schema(), title: title.into(), badge: None, hint: None, view: View::Error { message: message.into(), hint }, actions: vec![] }
    }

    /// Whether what a program wrote holds: known tones and kinds, sizes kept, and a custom
    /// type only when a view script draws it.
    pub fn check(&self, custom: &[String]) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!("schema {:?}: {SCHEMA}", self.schema));
        }
        let tone = |t: &Option<String>| match t {
            Some(t) if !TONES.contains(&t.as_str()) => Err(format!("tone {t:?}: one of {}", TONES.join(", "))),
            _ => Ok(()),
        };
        match &self.view {
            View::Table { columns, rows, explore, .. } => {
                if columns.len() > 24 || rows.len() > 5000 {
                    return Err("a table has up to 24 columns and 5000 rows".into());
                }
                for c in columns {
                    if !KINDS.contains(&c.kind.as_str()) {
                        return Err(format!("column {:?} kind {:?}: one of {}", c.key, c.kind, KINDS.join(", ")));
                    }
                }
                for r in rows {
                    tone(&r.tone)?;
                }
                if let Some(x) = explore {
                    for k in std::iter::once(&x.measure).chain(x.days.as_ref().map(|d| &d.key)).chain(&x.groups) {
                        if !columns.iter().any(|c| c.key == *k) {
                            return Err(format!("explore names {k:?}, which is not a column"));
                        }
                    }
                    if let Some(d) = &x.days {
                        if !cpt_client::days_of(&d.since).zip(cpt_client::days_of(&d.until)).is_some_and(|(a, b)| (0..MAX_DAYS).contains(&(b - a))) {
                            return Err(format!("explore days: since and until are YYYY-MM-DD, in order, up to {MAX_DAYS} days"));
                        }
                    }
                }
            }
            View::Tiles { tiles } => tiles.iter().try_for_each(|t| tone(&t.tone))?,
            View::List { items, .. } => items.iter().try_for_each(|i| tone(&i.tone))?,
            View::Timeline { events, .. } => events.iter().try_for_each(|e| tone(&e.tone))?,
            View::Calendar { entries, .. } => {
                if entries.len() > 5000 {
                    return Err("a calendar has up to 5000 entries".into());
                }
                let ok = |t: &str| {
                    let b = t.as_bytes();
                    b.len() >= 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().all(u8::is_ascii_digit)
                };
                for e in entries {
                    tone(&e.tone)?;
                    if !ok(&e.start) || e.end.as_deref().is_some_and(|t| !ok(t)) {
                        return Err(format!("calendar entry {:?}: start and end are YYYY-MM-DD or RFC 3339", e.key));
                    }
                }
            }
            View::Board { lanes, .. } => {
                if lanes.len() > 12 || lanes.iter().map(|l| l.items.len()).sum::<usize>() > 2000 {
                    return Err("a board has up to 12 lanes and 2000 cards".into());
                }
                for l in lanes {
                    tone(&l.tone)?;
                    l.items.iter().try_for_each(|i| tone(&i.tone))?;
                }
            }
            View::Text { .. } | View::Error { .. } => {}
            View::A2ui { components, .. } => {
                if components.len() > 500 {
                    return Err("an a2ui view has up to 500 components".into());
                }
                for c in components {
                    let id = c.get("id").and_then(Value::as_str).unwrap_or_default();
                    let ty = c.get("type").and_then(Value::as_str).unwrap_or_default();
                    if id.is_empty() || !ty.starts_with("ui:") {
                        return Err(format!("a2ui component {c}: an id and a ui:* type"));
                    }
                }
            }
            View::Custom(m) => {
                let t = m.get("type").and_then(Value::as_str).unwrap_or_default();
                if VIEWS.contains(&t) {
                    // A built-in type that did not read as one: say why.
                    let why = serde_json::from_value::<Strict>(Value::Object(m.clone())).err().map(|e| e.to_string()).unwrap_or_default();
                    return Err(format!("view {t} does not hold: {why}"));
                }
                if !custom.iter().any(|c| c == t) {
                    return Err(format!("view type {t:?}: one of {} or a registered view script", VIEWS.join(", ")));
                }
            }
        }
        Ok(())
    }

    /// Every action the panel offers: its own, and those of its rows, items, cards, entries.
    pub fn all_actions(&self) -> Vec<&Action> {
        let mut out: Vec<&Action> = self.actions.iter().collect();
        match &self.view {
            View::Table { rows, .. } => rows.iter().for_each(|r| out.extend(&r.actions)),
            View::List { items, .. } => items.iter().for_each(|i| out.extend(&i.actions)),
            View::Calendar { entries, .. } => entries.iter().for_each(|e| out.extend(&e.actions)),
            View::Board { lanes, .. } => lanes.iter().flat_map(|l| &l.items).for_each(|i| out.extend(&i.actions)),
            _ => {}
        }
        out
    }

    /// Keep only what belongs to `compartment` (rows, items, events that name another go).
    pub fn only(mut self, compartment: &str) -> Panel {
        let keep = |c: &Option<String>| c.as_deref().is_none_or(|c| c == compartment);
        match &mut self.view {
            View::Table { rows, .. } => rows.retain(|r| keep(&r.compartment)),
            View::List { items, .. } => items.retain(|i| keep(&i.compartment)),
            View::Timeline { events, .. } => events.retain(|e| keep(&e.compartment)),
            View::Calendar { entries, .. } => entries.retain(|e| keep(&e.compartment)),
            View::Board { lanes, .. } => lanes.iter_mut().for_each(|l| l.items.retain(|i| keep(&i.compartment))),
            _ => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_a2ui_view_is_checked() {
        let p = |v: serde_json::Value| -> Panel { serde_json::from_value(serde_json::json!({ "schema": SCHEMA, "title": "x", "view": v })).unwrap() };
        let ok =
            p(serde_json::json!({ "type": "a2ui", "components": [{ "id": "m", "type": "ui:metric", "props": { "label": "a", "value": 1 } }], "text": "a 1" }));
        assert!(matches!(ok.view, View::A2ui { .. }));
        assert!(ok.check(&[]).is_ok());
        let bad = p(serde_json::json!({ "type": "a2ui", "components": [{ "id": "m", "type": "script" }] }));
        assert!(bad.check(&[]).unwrap_err().contains("ui:*"));
        let many: Vec<_> = (0..501).map(|i| serde_json::json!({ "id": format!("c{i}"), "type": "ui:text" })).collect();
        assert!(p(serde_json::json!({ "type": "a2ui", "components": many })).check(&[]).is_err());
    }

    #[test]
    fn a_table_to_explore_names_its_own_columns_and_a_bounded_time() {
        let p = |x: Value| -> Result<(), String> {
            serde_json::from_value::<Panel>(json!({ "schema": SCHEMA, "title": "x", "view": { "type": "table",
                "columns": [{ "key": "cost", "label": "Cost", "kind": "money" }, { "key": "day", "label": "Day" }], "rows": [], "explore": x } }))
            .unwrap()
            .check(&[])
        };
        let days = |a: &str, b: &str| json!({ "lead": "l", "measure": "cost", "days": { "key": "day", "since": a, "until": b }, "groups": ["day"] });
        assert!(p(days("2026-12-01", "2026-12-30")).is_ok());
        assert!(p(days("2026-12-30", "2026-12-01")).is_err());
        assert!(p(days("2020-01-01", "2026-12-01")).is_err());
        assert!(p(days("soon", "2026-12-01")).is_err());
        assert!(p(json!({ "lead": "l", "measure": "price" })).unwrap_err().contains("price"));
    }

    #[test]
    fn a_program_panel_reads_and_is_checked() {
        let p: Panel = serde_json::from_value(json!({ "schema": "cpt.panel/1", "title": "CRM",
            "view": { "type": "table", "columns": [{ "key": "n", "label": "Name" }],
                      "rows": [{ "key": "1", "cells": { "n": "Acme" }, "tone": "warn", "actions": [{ "kind": "copy", "label": "c", "text": "1" }] }] } }))
        .unwrap();
        assert!(p.check(&[]).is_ok());
        let bad: Panel = serde_json::from_value(json!({ "schema": "cpt.panel/1", "title": "x", "view": { "type": "gantt", "bars": [] } })).unwrap();
        assert!(bad.check(&[]).is_err());
        assert!(bad.check(&["gantt".into()]).is_ok());
        // A board: lanes of cards, tones checked, filtered by compartment like a list.
        let b: Panel = serde_json::from_value(json!({ "schema": "cpt.panel/1", "title": "Desk",
            "view": { "type": "board", "lanes": [{ "key": "q", "title": "Queued", "tone": "info", "items": [
                { "title": "t1", "compartment": "a", "actions": [{ "kind": "program", "label": "Close", "panel": "desk", "name": "close:a:t1" }] },
                { "title": "t2", "compartment": "b" }] }] } }))
        .unwrap();
        assert!(b.check(&[]).is_ok());
        assert_eq!(b.all_actions().len(), 1);
        let View::Board { lanes, .. } = &b.clone().only("b").view else { panic!("a board") };
        assert_eq!(lanes[0].items.len(), 1);
        let bad: Panel = serde_json::from_value(json!({ "schema": "cpt.panel/1", "title": "x",
            "view": { "type": "board", "lanes": [{ "key": "q", "title": "Q", "tone": "pink", "items": [] }] } }))
        .unwrap();
        assert!(bad.check(&[]).is_err());
        // Only the kinds of action there are.
        assert!(serde_json::from_value::<Action>(json!({ "kind": "shell", "label": "x", "argv": ["rm"] })).is_err());
    }
}
