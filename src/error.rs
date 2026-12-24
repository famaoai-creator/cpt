//! The error a `cpt` command answers with: a message for the person and a kind for programs
//! (`cpt.error/1`). The kind is decided where the error is raised, never read back from the
//! message, so rewording a message does not change what a program sees or the exit code.

use std::fmt;

/// The variable naming a file where cpt also writes its `cpt.error/1` line, for a caller
/// whose stderr is the person's terminal (`cpt_client`'s `call_terminal`). cpt reads it and
/// removes it at once, so what cpt starts does not write there.
pub const ERROR_FILE_ENV: &str = "CPT_ERROR_FILE";

/// What kind of error, for a program to act on (`cpt.error/1`'s `kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The command line or the request does not fit the command.
    Usage,
    /// A compartment's budget stops it.
    Budget,
    /// The operator's gate refused it.
    Gate,
    /// Only a person at a terminal (or the operator) does it, not a session or a rule.
    PeopleOnly,
    /// The audit log cannot be trusted.
    AuditLog,
    /// What the command names does not exist.
    NotFound,
    /// The model, a label, a filter or a rule does not allow it.
    Refused,
    /// Anything else: the command did not run.
    Error,
}

impl Kind {
    pub const ALL: [Kind; 8] = [Kind::Usage, Kind::Budget, Kind::Gate, Kind::PeopleOnly, Kind::AuditLog, Kind::NotFound, Kind::Refused, Kind::Error];

    /// The word in `cpt.error/1`.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Usage => "usage",
            Kind::Budget => "budget",
            Kind::Gate => "gate",
            Kind::PeopleOnly => "people_only",
            Kind::AuditLog => "audit_log",
            Kind::NotFound => "not_found",
            Kind::Refused => "refused",
            Kind::Error => "error",
        }
    }

    /// The exit code: a refusal is an answer (1, as a denied check); the rest did not run (2).
    pub fn exit_code(self) -> u8 {
        match self {
            Kind::Refused | Kind::Gate | Kind::Budget | Kind::PeopleOnly => 1,
            _ => 2,
        }
    }
}

/// An error with its kind. A plain `String` becomes [`Kind::Error`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CptError {
    pub kind: Kind,
    pub message: String,
}

impl CptError {
    pub fn new(kind: Kind, message: impl Into<String>) -> CptError {
        CptError { kind, message: message.into() }
    }
    pub fn usage(message: impl Into<String>) -> CptError {
        CptError::new(Kind::Usage, message)
    }
    pub fn budget(message: impl Into<String>) -> CptError {
        CptError::new(Kind::Budget, message)
    }
    pub fn gate(message: impl Into<String>) -> CptError {
        CptError::new(Kind::Gate, message)
    }
    pub fn people_only(message: impl Into<String>) -> CptError {
        CptError::new(Kind::PeopleOnly, message)
    }
    pub fn audit_log(message: impl Into<String>) -> CptError {
        CptError::new(Kind::AuditLog, message)
    }
    pub fn not_found(message: impl Into<String>) -> CptError {
        CptError::new(Kind::NotFound, message)
    }
    pub fn refused(message: impl Into<String>) -> CptError {
        CptError::new(Kind::Refused, message)
    }

    /// The same kind, with the message rewritten (to add where it happened).
    pub fn context(self, f: impl FnOnce(&str) -> String) -> CptError {
        CptError { message: f(&self.message), kind: self.kind }
    }

    /// The `cpt.error/1` line.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "schema": "cpt.error/1", "error": self.message, "kind": self.kind.word() })
    }
}

impl From<String> for CptError {
    fn from(message: String) -> CptError {
        CptError::new(Kind::Error, message)
    }
}

impl From<&str> for CptError {
    fn from(message: &str) -> CptError {
        CptError::new(Kind::Error, message)
    }
}

/// For code that only reports the message (a log line, a field of a report): the kind is
/// left behind, so a path that answers a command keeps `CptError` instead.
impl From<CptError> for String {
    fn from(e: CptError) -> String {
        e.message
    }
}

/// In a report (a field of JSON), an error is its message, as a `String` error was.
impl serde::Serialize for CptError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.message)
    }
}

impl fmt::Display for CptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CptError {}

/// Give a `String` error a kind where it is raised: `….ok_or_else(|| format!(…)).kind(Kind::NotFound)?`.
pub trait WithKind<T> {
    fn kind(self, kind: Kind) -> Result<T, CptError>;
}

impl<T> WithKind<T> for Result<T, String> {
    fn kind(self, kind: Kind) -> Result<T, CptError> {
        self.map_err(|m| CptError::new(kind, m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_message_is_an_error_whatever_it_says() {
        let e: CptError = "the budget may not be refused; no compartment".into();
        assert_eq!((e.kind, e.kind.exit_code()), (Kind::Error, 2));
    }

    #[test]
    fn refusals_exit_1_and_the_rest_exit_2() {
        let ones: Vec<&str> = Kind::ALL.iter().filter(|k| k.exit_code() == 1).map(|k| k.word()).collect();
        assert_eq!(ones, ["budget", "gate", "people_only", "refused"]);
    }

    #[test]
    fn programs_built_on_cpt_exit_with_the_same_code_for_each_kind() {
        for k in Kind::ALL {
            let theirs = cpt_client::Error { kind: k.word().into(), message: String::new() };
            assert_eq!(theirs.exit_code(), k.exit_code(), "{}", k.word());
        }
    }

    #[test]
    fn context_keeps_the_kind() {
        let e = CptError::gate("no").context(|m| format!("tool x: {m}"));
        assert_eq!((e.kind, e.message.as_str()), (Kind::Gate, "tool x: no"));
    }
}
