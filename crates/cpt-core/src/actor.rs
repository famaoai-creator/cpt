//! Who did something, as the audit log and cpt's records name them (`by`).
//!
//! The host checks who is there (the terminal, the console's grant, a launch's key, a rule)
//! and writes what it found with [`Actor`]; whoever reads a `by` reads it back with
//! [`Actor::parse`], so that no two places take the same name for different actors. The name
//! is a record of what was checked, never a proof: a caller's own text is not one.
//!
//! An actor says by what authority it acted, not whether it is a person or an AI: cpt checks
//! the first and cannot tell the second. `person:` is how the operator's authority has always
//! been written in the log, whose old lines are never rewritten.
use core::fmt;

/// Who acted, by the authority cpt found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor<'a> {
    /// The operator: outside every session, at a terminal or through the console they let in.
    Operator(&'a str),
    /// The operator's word, as a channel their policy takes answers from carried it
    /// (`via`: `<compartment>/<channel>`). Whoever can write there can say it.
    Channel { user: &'a str, via: &'a str },
    /// An answer an extension that shows questions brought back.
    Surface(&'a str),
    /// A rule of the operator's policy, or one built into cpt, by its id.
    Rule(&'a str),
    /// An agent session, by its run where it is known.
    Session(Option<&'a str>),
    /// An external client, by what follows `external:` (its grant and destination).
    External(&'a str),
    /// A program outside every session, by the extension it runs as where it says one.
    Program(Option<&'a str>),
    /// cpt itself.
    Host,
    /// A name of none of these forms: no authority is read into it.
    Other(&'a str),
}

impl<'a> Actor<'a> {
    /// The actor a recorded name is of.
    pub fn parse(by: &'a str) -> Actor<'a> {
        match by {
            "agent" => return Actor::Session(None),
            "program" => return Actor::Program(None),
            "cpt" => return Actor::Host,
            _ => {}
        }
        if let Some(name) = by.strip_prefix("person via ") {
            return Actor::Surface(name);
        }
        match by.split_once(':') {
            // An account's own name may hold an `@`; only a channel's address holds a `/` after it.
            Some(("person", rest)) => match rest.rsplit_once('@') {
                Some((user, via)) if via.contains('/') => Actor::Channel { user, via },
                _ => Actor::Operator(rest),
            },
            // `policy:<id> (owner <owner>)`; one that names no rule is no rule's.
            Some(("policy", rest)) => match rest.split(' ').next() {
                Some(id) if !id.is_empty() => Actor::Rule(id),
                _ => Actor::Other(by),
            },
            Some(("agent", run)) => Actor::Session(Some(run)),
            Some(("external", client)) => Actor::External(client),
            Some(("program", ext)) => Actor::Program(Some(ext)),
            _ => Actor::Other(by),
        }
    }

    /// Whether it is the operator's own word: given at a terminal or the console, or carried
    /// by a channel. What a channel may not carry asks for [`Actor::Operator`] itself.
    pub fn speaks_for_operator(&self) -> bool {
        matches!(self, Actor::Operator(_) | Actor::Channel { .. })
    }
}

impl fmt::Display for Actor<'_> {
    /// As it is recorded; [`Actor::parse`] reads it back.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Actor::Operator(name) => write!(f, "person:{name}"),
            Actor::Channel { user, via } => write!(f, "person:{user}@{via}"),
            Actor::Surface(ext) => write!(f, "person via {ext}"),
            Actor::Rule(id) => write!(f, "policy:{id}"),
            Actor::Session(Some(run)) => write!(f, "agent:{run}"),
            Actor::Session(None) => f.write_str("agent"),
            Actor::External(client) => write!(f, "external:{client}"),
            Actor::Program(Some(ext)) => write!(f, "program:{ext}"),
            Actor::Program(None) => f.write_str("program"),
            Actor::Host => f.write_str("cpt"),
            Actor::Other(by) => f.write_str(by),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    /// Every form written today or kept in an older log, and the actor it is of.
    const NAMES: &[(&str, Actor)] = &[
        ("person:taro", Actor::Operator("taro")),
        ("person:taro@example.com", Actor::Operator("taro@example.com")),
        ("person:", Actor::Operator("")),
        ("person:U0@b/slack", Actor::Channel { user: "U0", via: "b/slack" }),
        ("person:a@b.c@b/mail", Actor::Channel { user: "a@b.c", via: "b/mail" }),
        ("person via bot", Actor::Surface("bot")),
        ("policy:r-1", Actor::Rule("r-1")),
        ("agent", Actor::Session(None)),
        ("agent:r1", Actor::Session(Some("r1"))),
        ("external:g-1:claude", Actor::External("g-1:claude")),
        ("program", Actor::Program(None)),
        ("program:ops", Actor::Program(Some("ops"))),
        ("cpt", Actor::Host),
        ("", Actor::Other("")),
        ("person", Actor::Other("person")),
        ("Person:taro", Actor::Other("Person:taro")),
        (" person:taro", Actor::Other(" person:taro")),
        ("policy:", Actor::Other("policy:")),
        ("breaker", Actor::Other("breaker")),
        ("first use", Actor::Other("first use")),
    ];

    #[test]
    fn a_name_is_read_back_as_the_actor_it_was_written_for() {
        for (by, actor) in NAMES {
            assert_eq!(Actor::parse(by), *actor, "{by:?}");
            assert_eq!(actor.to_string(), *by);
        }
        // What follows a rule's id is said for a reader: whose rule it is.
        for by in ["policy:r-1 (owner Taro)", "policy:r-1 (cpt (built-in))", "policy:r-1 (owner person:me)"] {
            assert_eq!(Actor::parse(by), Actor::Rule("r-1"));
        }
    }

    /// The checks each caller made on the text before this module, over every form.
    #[test]
    fn it_reads_what_the_prefix_checks_read() {
        for (by, _) in NAMES {
            let a = Actor::parse(by);
            assert_eq!(a.speaks_for_operator(), by.starts_with("person:"), "{by:?}");
            let channel = by.strip_prefix("person:").is_some_and(|r| r.rsplit_once('@').is_some_and(|(_, via)| via.contains('/')));
            assert_eq!(matches!(a, Actor::Channel { .. }), channel, "{by:?}");
            let run = by.strip_prefix("agent:");
            assert_eq!(if let Actor::Session(r) = a { r } else { None }, run, "{by:?}");
            assert_eq!(matches!(a, Actor::External(_)), by.starts_with("external:"), "{by:?}");
            let rule = by.strip_prefix("policy:").and_then(|x| x.split(' ').next()).filter(|x| !x.is_empty());
            assert_eq!(if let Actor::Rule(r) = a { Some(r) } else { None }, rule, "{by:?}");
        }
    }
}
