//! What waits on the person in this grant's compartment: the open questions of `cpt queue`,
//! the loops that stalled, and how its deliveries stand. Reading it answers nothing and
//! confers no authority.
use super::*;
use crate::queue::{Question, State};

const PAGE: usize = 20;
const PAGE_MAX: usize = 50;
const TEXT_CHARS: usize = 500;

pub(super) fn fields() -> Value {
    json!({
        "limit": { "type": "integer", "minimum": 1, "maximum": PAGE_MAX, "default": PAGE },
        "offset": { "type": "integer", "minimum": 0, "maximum": u32::MAX }
    })
}

/// The text of `q` a client outside may read, or why it may not. A question that carries
/// another compartment's information is the terminal's. Of the rest only these kinds are
/// told: the others hold what the person has not let out or in yet (a message, a write's
/// arguments, held content, an item nobody dispatched), a note to the person may quote an
/// error, a path or a file's difference, and a new kind is not told until it is added here.
fn text(q: &Question) -> Result<&str, &'static str> {
    let own = q.title.own().ok_or("carries another compartment's information")?;
    match q.decision.as_str() {
        "accept" | "answer" => Ok(own),
        "inform" => Err("a note to the person, which may quote errors, paths or files"),
        _ => Err("holds what the person has not decided on yet"),
    }
}

/// The tool of this bridge that shows more of what `q` is about.
fn details(q: &Question) -> Option<Value> {
    if let Some(d) = &q.decides {
        return Some(json!({ "tool": "decisions", "arguments": { "case": d.case, "issue": d.issue } }));
    }
    let id = q.subject.strip_prefix("work:")?.strip_prefix(q.compartment.as_str())?.strip_prefix(':')?;
    (q.decision == "accept").then(|| json!({ "tool": "resume", "arguments": { "id": id } }))
}

fn row(q: &Question) -> Value {
    let mut row = json!({ "id": q.id, "kind": q.kind, "decision": q.decision, "since": q.created });
    match text(q) {
        Ok(t) => {
            let shown = cpt_client::clip(t, TEXT_CHARS);
            if shown != t {
                row["text_truncated"] = json!(true);
            }
            row["text"] = json!(shown);
        }
        Err(why) => row["text_withheld"] = json!(why),
    }
    if let Some(d) = details(q) {
        row["details"] = d;
    }
    row
}

impl ExternalServer {
    pub(super) fn waiting(&self, live: &Live, a: &Value) -> Result<String, CptError> {
        if !a.is_null() && !a.is_object() {
            return Err(CptError::usage("expected an arguments object"));
        }
        let number = |key: &str, default: usize, ok: std::ops::RangeInclusive<u64>| match a.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .filter(|n| ok.contains(n))
                .map(|n| n as usize)
                .ok_or_else(|| CptError::usage(format!("{key} must be {} through {}", ok.start(), ok.end()))),
        };
        let limit = number("limit", PAGE, 1..=PAGE_MAX as u64)?;
        let offset = number("offset", 0, 0..=u32::MAX as u64)?;
        let c = &live.grant.compartment;
        let now = crate::clock::now_unix();
        // The queue and the loops are the whole tree's: an error may name another compartment
        // or its files, so the client gets only where the person looks.
        let unread = |what: &str, look: &str| CptError::from(format!("{what} cannot be read; the person checks it with {look}"));
        let mut open = crate::queue::sync(&live.grant.root, &self.state_dir, now).map_err(|_| unread("the queue", "cpt queue"))?;
        open.retain(|q| &q.compartment == c && q.state == State::Open);
        open.sort_by_key(|q| (q.created, q.id.len(), q.id.clone()));
        let config = self.config_dir.as_deref().ok_or("missing config")?;
        let loops = crate::loops::read(config).map_err(|_| unread("the loops", "cpt loop list"))?;
        let stalled: Vec<Value> = loops
            .iter()
            .filter(|l| &l.compartment == c)
            .filter_map(|l| Some((l, crate::loops::stalled_word(&self.state_dir, l, now)?)))
            .map(|(l, (word, since))| json!({ "name": l.name, "reason": word, "last_success_or_install": since, "every_seconds": l.every }))
            .collect();
        // Counts, ages and the failure's class only: an envelope's words, channel and
        // destination stay inside, and a delivery that never arrived is still visible.
        let delivery_health = crate::channel::delivery_health(&self.state_dir, c, now).map_err(|_| unread("the deliveries", "cpt send status"))?;
        let rows: Vec<Value> = open.iter().skip(offset).take(limit).map(row).collect();
        let end = offset.saturating_add(rows.len());
        let out = json!({ "compartment": c, "open_count": open.len(), "questions": rows,
            "next_offset": (end < open.len()).then_some(end), "stalled_loops": stalled,
            "delivery_health": delivery_health });
        self.audit(
            live,
            "waiting",
            "read",
            true,
            None,
            json!({ "count": open.len(), "stalled": stalled.len(),
            "sending": delivery_health["sending_count"], "stuck": delivery_health["stuck_count"] }),
        )?;
        Ok(pretty(&out))
    }
}
