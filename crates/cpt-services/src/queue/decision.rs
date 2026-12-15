//! Presentation of pending decisions. The host selects eligible records, clips previews,
//! verifies provenance and supplies the target version. No choice grants permission.
use super::{Said, Waiting};
pub use crate::agenda::AgendaAction;
use std::fmt::Display;

/// For `Work`, `ended` says why the work's matter ended, if it did: nobody waits for it then.
/// For `Act`, `waits` says what it waits for besides the person (a rule's keys at the next
/// tick, or why the last tick left it); empty: nothing said.
/// `Scout` is a proposal of next work made from the compartment's records: taken into its
/// intake or dropped.
pub enum Decision<'a> {
    Work { id: &'a str, goal: String, ended: Option<&'a str> },
    Send { id: &'a str, channel: &'a str, to: &'a str, thread: Option<&'a str>, text: &'a str, carries: bool },
    Act { id: &'a str, effect: String, action: String, matter: Option<&'a str>, flags: Vec<String>, waits: &'a str, args: String, carries: bool },
    Filter { sha256: &'a str, stage: &'a str, findings: Vec<(&'a str, &'a str, &'a str)> },
    Promote { note: &'a str, why: &'a str, by: &'a str, version_known: bool },
    Proposal { id: &'a str, decision: &'a str, title: String },
    Agenda { id: &'a str, action: AgendaAction, source: &'a str, title: &'a str, start: &'a str, end: Option<&'a str> },
    Dispatch { item: &'a str, proposed: &'a str, triage: Option<&'a str>, destinations: Vec<&'a str> },
    Scout { id: &'a str, title: String },
}

impl Decision<'_> {
    pub fn waiting<C: Display>(self, c: C, version: String) -> Waiting<C> {
        let (decision, subject, title, options, carries) = match self {
            Self::Work { id, goal, ended } => {
                let ended = ended.map(|why| format!(" — {why}: nobody waits for it")).unwrap_or_default();
                ("accept", format!("work:{c}:{id}"), format!("work {id}: {goal}{ended}"), vec!["accept", "rework", "reject"], false)
            }
            Self::Send { id, channel, to, thread, text, carries } => {
                // The person approves the entire message, including line breaks.
                let thread = thread.map(|t| format!(" (thread {t})")).unwrap_or_default();
                ("send", format!("send:{c}:{id}"), format!("send {id} on {channel} to {to}{thread}:\n{text}"), vec!["send", "withdraw"], carries)
            }
            Self::Act { id, effect, action, matter, flags, waits, args, carries } => {
                let matter = matter.map(|m| format!(" for matter {m}")).unwrap_or_default();
                let flags = if flags.is_empty() { String::new() } else { format!(" — a filter flagged: {}", flags.join(", ")) };
                let waits = if waits.is_empty() { String::new() } else { format!(" — waits: {waits}") };
                let title = format!("write {id} ({effect}) as {action}{matter}{flags}{waits}:\n{args}");
                ("act", format!("act:{c}:{id}"), title, vec!["deliver", "withdraw"], carries)
            }
            Self::Filter { sha256, stage, findings } => {
                let found = findings.into_iter().map(|(kind, filter, note)| format!("{kind} ({filter}): {note}")).collect::<Vec<_>>().join("; ");
                let prefix = sha256.get(..12).unwrap_or(sha256);
                let title = format!("a filter holds content at {stage} ({prefix}): {found}. pass lets it through; keep leaves it held. cpt filter list --compartment {c} shows it");
                ("filter", format!("filter:{c}:{sha256}"), title, vec!["pass", "keep"], false)
            }
            Self::Promote { note, why, by, version_known } => {
                let title = format!("make {c}/knowledge/{note} common (every compartment reads it): {why} — proposed by {by}");
                ("promote", format!("promote:{c}:{note}"), title, if version_known { vec!["promote", "keep"] } else { vec!["keep"] }, false)
            }
            Self::Proposal { id, decision, title } => (decision, format!("proposal:{id}"), title, vec!["apply", "reject"], false),
            Self::Agenda { id, action, source, title, start, end } => {
                let what = match action {
                    AgendaAction::Add => "add to",
                    AgendaAction::Change => "change on",
                    AgendaAction::Cancel => "cancel on",
                };
                let end = end.map(|e| format!(" – {e}")).unwrap_or_default();
                ("agenda", format!("agenda:{c}:{id}"), format!("{what} {c}'s agenda (from {source}): {title} — {start}{end}"), vec!["accept", "decline"], false)
            }
            Self::Dispatch { item, proposed, triage, mut destinations } => {
                let triage = triage.map(|t| format!(" — {t}")).unwrap_or_default();
                destinations.push("keep");
                ("dispatch", format!("dispatch:{item}"), format!("item {item}: proposed for {proposed}{triage}"), destinations, false)
            }
            Self::Scout { id, title } => ("dispatch", format!("scout:{c}:{id}"), title, vec!["take", "drop"], false),
        };
        (c, decision.into(), subject, Said::new(title, carries), options.into_iter().map(String::from).collect(), carries, version)
    }
}
