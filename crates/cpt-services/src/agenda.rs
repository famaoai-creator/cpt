//! Agenda history and date windows. The host supplies scoped rows, dates and work status.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// One thing on the agenda, as it stands.
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub id: String,
    pub compartment: String,
    /// due | event | reminder, or `expires` (an agreement's or a compartment's end).
    pub kind: String,
    pub title: String,
    /// As given: `YYYY-MM-DD` (the whole day) or a time with its zone.
    pub start: String,
    pub start_unix: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_unix: Option<i64>,
    pub all_day: bool,
    /// What it is about: `work:<id>`, `case:<case>`, `agreement:<id>`, or a word of the
    /// person's.
    pub refs: Vec<String>,
    /// open | done | cancelled
    pub state: String,
    /// A due date passed with the thing not done.
    pub overdue: bool,
    /// Where it comes from: `person` (cpt agenda add) or what cpt read it from.
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The state of the work it refers to (open, delivered, accepted, rejected).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Every line that made it what it is: who said what, when.
    pub history: Vec<Value>,
}

/// What a proposal would do to the agenda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgendaAction {
    Add,
    Change,
    Cancel,
}

/// Calendar values normalized by the host for comparison with scoped entries.
pub struct Incoming<'a> {
    pub kind: &'a str,
    pub title: &'a str,
    pub start: &'a str,
    pub end: Option<&'a str>,
    pub cancelled: bool,
}

impl Incoming<'_> {
    /// Keep the matched entry even for a no-op. It identifies the proposal version.
    pub fn compare<'a>(&self, entries: &'a [Item], reference: &str) -> (Option<&'a Item>, Option<AgendaAction>) {
        let mut last = None;
        for item in entries.iter().filter(|i| i.refs.iter().any(|r| r == reference)) {
            if item.state == "cancelled" {
                last = Some(item);
                continue;
            }
            let action = if self.cancelled {
                Some(AgendaAction::Cancel)
            } else if item.kind != self.kind || item.title != self.title || item.start != self.start || item.end.as_deref() != self.end {
                Some(AgendaAction::Change)
            } else {
                None
            };
            return (Some(item), action);
        }
        (last, (!self.cancelled).then_some(AgendaAction::Add))
    }
}

/// A date without a time spans a whole day.
pub fn all_day(text: &str) -> bool {
    text.trim().len() == 10
}

/// When it ends: its end (a date: the end of that day), or the end of its day, or its start.
pub fn ends(i: &Item) -> i64 {
    match (i.end_unix, i.end.as_deref()) {
        (Some(e), Some(t)) if all_day(t) => e + 86_400,
        (Some(e), _) => e,
        _ if i.all_day => i.start_unix + 86_400,
        _ => i.start_unix,
    }
}

/// Reconstruct one compartment's entries in audit order.
pub fn replay(compartment: &str, entries: Vec<Value>, parse: fn(&str) -> Option<i64>) -> BTreeMap<String, Item> {
    let when = |s: &str| parse(s).map(|t| (t, all_day(s)));
    let mut items: BTreeMap<String, Item> = BTreeMap::new();
    for l in entries {
        let id = l["entry"].as_str().unwrap_or_default().to_owned();
        let line = json!({ "event": l["event"], "at": l["time"], "by": l["by"], "reason": l["reason"] });
        match l["event"].as_str() {
            Some("agenda-add") => {
                let start = l["start"].as_str().unwrap_or_default().to_owned();
                let Some((start_unix, all_day)) = when(&start) else {
                    continue;
                };
                let end = l["end"].as_str().map(str::to_owned);
                items.insert(
                    id.clone(),
                    Item {
                        id,
                        compartment: compartment.to_owned(),
                        kind: l["kind"].as_str().unwrap_or("due").to_owned(),
                        title: l["title"].as_str().unwrap_or_default().to_owned(),
                        start,
                        start_unix,
                        all_day,
                        end_unix: end.as_deref().and_then(parse),
                        end,
                        refs: l["refs"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_owned)).collect(),
                        state: "open".into(),
                        overdue: false,
                        source: "person".into(),
                        note: l["note"].as_str().map(str::to_owned),
                        work: None,
                        by: l["by"].as_str().map(str::to_owned),
                        history: vec![line],
                    },
                );
            }
            Some(e) => {
                let Some(i) = items.get_mut(&id) else {
                    continue;
                };
                match e {
                    "agenda-change" => {
                        if let Some(k) = l["kind"].as_str() {
                            i.kind = k.to_owned();
                        }
                        if let Some(t) = l["title"].as_str() {
                            i.title = t.to_owned();
                        }
                        if let Some(s) = l["start"].as_str() {
                            if let Some((u, d)) = when(s) {
                                i.start = s.to_owned();
                                i.start_unix = u;
                                i.all_day = d;
                            }
                        }
                        if l["end_cleared"] == true {
                            i.end = None;
                            i.end_unix = None;
                        }
                        if let Some(e) = l["end"].as_str() {
                            i.end = Some(e.to_owned());
                            i.end_unix = parse(e);
                        }
                        if let Some(r) = l["refs"].as_array() {
                            i.refs = r.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect();
                        }
                        if let Some(n) = l["note"].as_str() {
                            i.note = Some(n.to_owned()).filter(|n| !n.is_empty());
                        }
                    }
                    "agenda-done" => i.state = "done".into(),
                    "agenda-cancel" => i.state = "cancelled".into(),
                    "agenda-reopen" => i.state = "open".into(),
                    _ => continue,
                }
                i.history.push(line);
            }
            None => {}
        }
    }
    items
}

/// Include overdue work even outside the requested window.
pub fn visible(mut out: Vec<Item>, now: i64, from: Option<i64>, to: Option<i64>, closed: bool) -> Vec<Item> {
    for i in &mut out {
        // A due date of a work is met when the work is accepted (or will not be done).
        let met = matches!(i.work.as_deref(), Some("accepted" | "rejected"));
        i.overdue = i.kind == "due" && i.state == "open" && !met && ends(i) <= now;
    }
    out.retain(|i| {
        (closed || i.state == "open" || i.source != "person") && (i.overdue || (from.is_none_or(|f| ends(i) >= f) && to.is_none_or(|t| i.start_unix < t)))
    });
    out.sort_by(|a, b| (a.start_unix, &a.compartment, &a.id).cmp(&(b.start_unix, &b.compartment, &b.id)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_changes_prefer_the_first_active_match_then_the_last_cancelled() {
        let row = json!({"event":"agenda-add","entry":"a","kind":"event","title":"T","start":"2026-01-01","refs":["r"]});
        let item = replay("c", vec![row], |_| Some(0)).remove("a").unwrap();
        let mut entries = vec![item.clone(), item.clone(), item];
        entries[0].state = "cancelled".into();
        let mut e = Incoming { kind: "event", title: "T", start: "2026-01-01", end: None, cancelled: false };
        assert_eq!(e.compare(&entries, "other").1, Some(AgendaAction::Add));
        let (entry, action) = e.compare(&entries, "r");
        assert!(std::ptr::eq(entry.unwrap(), &entries[1]));
        assert_eq!(action, None);
        e.end = Some("2026-01-02");
        assert_eq!(e.compare(&entries, "r").1, Some(AgendaAction::Change));
        e.cancelled = true;
        assert_eq!(e.compare(&entries, "r").1, Some(AgendaAction::Cancel));
        entries[1].state = "cancelled".into();
        entries[2].state = "cancelled".into();
        let (entry, action) = e.compare(&entries, "r");
        assert!(std::ptr::eq(entry.unwrap(), &entries[2]));
        assert_eq!(action, None);
        e.cancelled = false;
        assert_eq!(e.compare(&entries, "r").1, Some(AgendaAction::Add));
    }

    #[test]
    fn reopening_restores_an_overdue_deadline_until_the_work_is_accepted() {
        let rows = vec![
            json!({"event":"agenda-add","entry":"a","start":"2026-01-01","end":"2026-01-02"}),
            json!({"event":"agenda-change","entry":"a","end_cleared":true}),
            json!({"event":"agenda-done","entry":"a"}),
            json!({"event":"agenda-reopen","entry":"a"}),
        ];
        let mut item = replay("a", rows, |s| match s {
            "2026-01-01" => Some(0),
            "2026-01-02" => Some(86400),
            _ => None,
        })
        .remove("a")
        .unwrap();
        assert_eq!(item.history.len(), 4);
        let later = |i: &Item, now| visible(vec![i.clone()], now, Some(200000), None, false);
        assert!(later(&item, 86399).is_empty());
        assert!(later(&item, 86400)[0].overdue);
        item.work = Some("accepted".into());
        assert!(later(&item, 86400).is_empty());
    }
}
