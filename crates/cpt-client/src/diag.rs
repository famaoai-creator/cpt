//! One way to say something to whoever operates cpt: a warning, a notice, or (when asked
//! for) a line that helps find a fault. Never a command's answer or its error; those keep
//! their own contracts (`cpt.error/1`).
//!
//! At a terminal a line reads `cpt: <message>`. Anywhere else (a log file, a scheduler, an
//! MCP host) it is one `cpt.diagnostic/1` JSON line with the time, the process, the run and
//! compartment when known, and an event name to search for, so lines of several programs on
//! one stream can be told apart.
//!
//! The message is text the caller may show. Nothing here reads arguments, payloads or the
//! environment's values (but `CPT_RUN`, `CPT_LOG` and `CPT_OUTPUT`), so no secret comes out
//! through it that the caller did not put in.
use std::io::{IsTerminal, Write};

use serde_json::{json, Value};

/// The schema of a line written where standard error is not a terminal.
pub const SCHEMA: &str = "cpt.diagnostic/1";
/// What is kept of `CPT_RUN`: the environment is not this program's to trust.
const MAX_RUN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Something did not happen as it should, and the command goes on.
    Warn,
    /// What cpt did or is about to do.
    Note,
    /// Written only with `CPT_LOG=debug`.
    Debug,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Warn => "warn",
            Level::Note => "note",
            Level::Debug => "debug",
        }
    }
}

/// Whether what goes to standard error beside the sentences is JSON: it is not a terminal,
/// or `CPT_OUTPUT=json`. One rule for diagnostics and for the `cpt.error/1` line.
pub fn json_wanted() -> bool {
    std::env::var("CPT_OUTPUT").is_ok_and(|v| v == "json") || !std::io::stderr().is_terminal()
}

/// Whether [`Level::Debug`] lines are written (`CPT_LOG=debug`). Any other value is the
/// default: warnings and notices.
pub fn debugging() -> bool {
    std::env::var(crate::env::LOG).is_ok_and(|v| v == "debug")
}

/// Who speaks, and for which compartment: `Diag::new("cpt-ops").compartment("company-a")`.
/// cpt itself is [`CPT`].
#[derive(Debug, Clone, Copy)]
pub struct Diag<'a> {
    program: &'a str,
    compartment: Option<&'a str>,
}

/// cpt's own diagnostics, of no one compartment.
pub const CPT: Diag<'static> = Diag::new("cpt");

impl<'a> Diag<'a> {
    pub const fn new(program: &'a str) -> Self {
        Diag { program, compartment: None }
    }

    /// The compartment the lines are about, when the caller knows it (`Some`, or the id).
    pub fn compartment(self, id: impl Into<Option<&'a str>>) -> Self {
        Diag { program: self.program, compartment: id.into() }
    }

    pub fn warn(&self, event: &str, message: impl std::fmt::Display) {
        self.write(Level::Warn, event, &message.to_string());
    }

    pub fn note(&self, event: &str, message: impl std::fmt::Display) {
        self.write(Level::Note, event, &message.to_string());
    }

    /// Written only when [`debugging`].
    pub fn debug(&self, event: &str, message: impl std::fmt::Display) {
        if debugging() {
            self.write(Level::Debug, event, &message.to_string());
        }
    }

    fn write(&self, level: Level, event: &str, message: &str) {
        let line = if json_wanted() {
            let run = std::env::var(crate::env::RUN).ok().filter(|r| !r.is_empty());
            self.json(level, event, message, crate::now_unix(), run.as_deref()).to_string()
        } else {
            self.sentence(message)
        };
        // One write for the line, so two threads' lines do not mix. A standard error that is
        // closed is no reason to stop the command.
        let _ = std::io::stderr().lock().write_all(format!("{line}\n").as_bytes());
    }

    /// The line at a terminal, which obeys none of the message (see [`crate::name::shown`]).
    fn sentence(&self, message: &str) -> String {
        format!("{}: {}", self.program, crate::name::shown(message))
    }

    fn json(&self, level: Level, event: &str, message: &str, now: i64, run: Option<&str>) -> Value {
        let mut v = json!({
            "schema": SCHEMA,
            "at": crate::rfc3339_unix(now),
            "program": self.program,
            "pid": std::process::id(),
            "level": level.name(),
            "event": event,
            "message": message,
        });
        if let Some(r) = run {
            v["run"] = json!(crate::clip(r, MAX_RUN));
        }
        if let Some(c) = self.compartment {
            v["compartment"] = json!(c);
        }
        v
    }
}

/// [`CPT`]'s [`Diag::warn`].
pub fn warn(event: &str, message: impl std::fmt::Display) {
    CPT.warn(event, message);
}

/// [`CPT`]'s [`Diag::note`].
pub fn note(event: &str, message: impl std::fmt::Display) {
    CPT.note(event, message);
}

/// [`CPT`]'s [`Diag::debug`].
pub fn debug(event: &str, message: impl std::fmt::Display) {
    CPT.debug(event, message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_reads_the_sentence_and_obeys_none_of_it() {
        assert_eq!(CPT.sentence("the index was rebuilt"), "cpt: the index was rebuilt");
        assert_eq!(Diag::new("cpt agent").sentence("one\ntwo"), "cpt agent: one\ntwo");
        let s = CPT.sentence("a\u{1b}[2Kb\rc");
        assert!(!s.contains('\u{1b}') && !s.contains('\r'), "{s:?}");
    }

    #[test]
    fn off_a_terminal_it_is_one_json_line_with_the_time_run_and_compartment() {
        let v =
            CPT.compartment("company-a").json(Level::Warn, "mcp.audit", "a refusal is not in the audit log:\n\u{1b}[2K full", 1_796_366_096, Some("run-1-2"));
        assert_eq!(
            v,
            json!({
                "schema": "cpt.diagnostic/1", "at": "2026-12-04T06:34:56Z", "program": "cpt", "pid": std::process::id(), "level": "warn", "event": "mcp.audit",
                "message": "a refusal is not in the audit log:\n\u{1b}[2K full", "run": "run-1-2", "compartment": "company-a",
            })
        );
        // The encoder escapes what a terminal or a line reader would obey.
        let line = v.to_string();
        assert!(!line.contains('\n') && !line.contains('\u{1b}'), "{line}");
        // Unknown run and compartment are left out, not written empty.
        let bare = CPT.json(Level::Debug, "x", "m", 0, None);
        assert!(bare.get("run").is_none() && bare.get("compartment").is_none());
        assert_eq!(bare["level"], "debug");
        // A run from the environment is cut, never passed on whole.
        let long = "r".repeat(500);
        assert_eq!(CPT.json(Level::Note, "x", "m", 0, Some(&long))["run"].as_str().unwrap().chars().count(), MAX_RUN + 1);
    }
}
