//! The one wildcard of permissions: which names (a connector's tools, a rule's operations,
//! who decided) a written pattern takes. Every place that decides access by a pattern asks
//! here, so a pattern means the same in `connections.toml` (`reads`, `effects`, `confirm`),
//! `autonomy.toml` (`what`, `tools`), `kit.toml` and a process's `by`.
//!
//! A pattern is one of:
//! - a name (`search_issues`): that name only;
//! - `*`: every name;
//! - `<start>*` (`get_*`): the names that start so, the start itself among them;
//! - `*<end>` (`*_list`): the names that end so, the end itself among them.
//!
//! Matching is by bytes, so case counts (`Get_*` does not take `get_x`). Nothing else is a
//! pattern: an empty one, `**`, a `*` in the middle or two of them name nothing, and the
//! loaders refuse them with [`PatternError`]'s advice. Where a loader allows fewer forms (a
//! rule's `what` takes no `*<end>`), it says so through [`Pattern::operation`].
use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern<'a> {
    /// `*`.
    Any,
    /// A name without `*`.
    Exact(&'a str),
    /// `<start>*`, the start not empty.
    Prefix(&'a str),
    /// `*<end>`, the end not empty.
    Suffix(&'a str),
}

/// Why a written pattern is not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    /// `""`.
    Empty,
    /// A `*` that is not the whole pattern, its first character or its last: `**`, `a*b`,
    /// `*a*`.
    Star,
    /// `*<end>` where only a name, `*` or `<start>*` is taken (a rule's `what`).
    Suffix,
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PatternError::Empty => "an empty pattern names nothing: write the name, or \"*\" for every name",
            PatternError::Star => {
                "a '*' goes alone, or once at the start or once at the end (\"get_*\", \"*_list\"); \
                 a '*' elsewhere or a second one names nothing (cpt once read some of them as a literal '*'): \
                 write the names, or split it into such patterns"
            }
            PatternError::Suffix => {
                "\"*<end>\" is not taken here (cpt once read it as a name spelled with the '*'): \
                 write the operations, \"*\" or \"<start>*\""
            }
        })
    }
}

impl core::error::Error for PatternError {}

impl<'a> Pattern<'a> {
    /// The pattern `p` is written as, or why it is none.
    pub fn parse(p: &'a str) -> Result<Self, PatternError> {
        if p.is_empty() {
            return Err(PatternError::Empty);
        }
        if p == "*" {
            return Ok(Pattern::Any);
        }
        let (pattern, inner) = match (p.strip_suffix('*'), p.strip_prefix('*')) {
            (Some(start), _) => (Pattern::Prefix(start), start),
            (_, Some(end)) => (Pattern::Suffix(end), end),
            _ => (Pattern::Exact(p), p),
        };
        if inner.contains('*') {
            return Err(PatternError::Star);
        }
        Ok(pattern)
    }

    /// A rule's operation pattern (`what`): a name, `*` or `<start>*` (`matter:company-b/*`).
    pub fn operation(p: &'a str) -> Result<Self, PatternError> {
        match Self::parse(p)? {
            Pattern::Suffix(_) => Err(PatternError::Suffix),
            x => Ok(x),
        }
    }

    /// Whether `name` is among the names this pattern takes.
    pub fn matches(self, name: &str) -> bool {
        match self {
            Pattern::Any => true,
            Pattern::Exact(n) => name == n,
            Pattern::Prefix(start) => name.starts_with(start),
            Pattern::Suffix(end) => name.ends_with(end),
        }
    }
}

/// Whether the pattern written `pattern` takes `name`. A pattern that is none takes nothing.
pub fn matches(pattern: &str, name: &str) -> bool {
    Pattern::parse(pattern).is_ok_and(|p| p.matches(name))
}

/// Whether any of `patterns` takes `name`.
pub fn any_matches<S: AsRef<str>>(patterns: &[S], name: &str) -> bool {
    patterns.iter().any(|p| matches(p.as_ref(), name))
}

/// Whether the rule's operation pattern `pattern` takes `operation`. With `explicit_only`
/// (an operation no rule took before it was delegable) only its name does: `*` and
/// `<start>*` do not. `*<end>` takes nothing (see [`Pattern::operation`]).
pub fn matches_operation(pattern: &str, operation: &str, explicit_only: bool) -> bool {
    match Pattern::operation(pattern) {
        Ok(Pattern::Exact(n)) => n == operation,
        Ok(p) => !explicit_only && p.matches(operation),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use alloc::{format, vec};

    /// The answers before the matchers were one: `connect::reads_tool` and
    /// `cpt_core::matches_operation` as they were written.
    fn old_reads_tool(p: &str, tool: &str) -> bool {
        match (p.strip_suffix('*'), p.strip_prefix('*')) {
            (Some(pre), _) => tool.starts_with(pre),
            (_, Some(suf)) => tool.ends_with(suf),
            _ => p == tool,
        }
    }
    fn old_matches_operation(p: &str, op: &str, explicit_only: bool) -> bool {
        p == op || (!explicit_only && p.strip_suffix('*').is_some_and(|s| op.starts_with(s)))
    }

    #[test]
    fn each_written_pattern_takes_these_names() {
        // (pattern, name, takes as a tool pattern, takes as an operation, explicit only)
        #[rustfmt::skip]
        let table: &[(&str, &str, bool, bool, bool)] = &[
            ("get_issue", "get_issue", true, true, true),
            ("get_issue", "get_issues", false, false, false),
            ("get_issue", "Get_issue", false, false, false),
            ("*", "anything", true, true, false),
            ("*", "", true, true, false),
            ("*", "*", true, true, false),
            ("get_*", "get_", true, true, false),
            ("get_*", "get_x", true, true, false),
            ("get_*", "Get_x", false, false, false),
            ("get_*", "x_get_", false, false, false),
            ("matter:a/*", "matter:a/1", true, true, false),
            ("matter:a/*", "matter:b/1", false, false, false),
            ("*_list", "repos_list", true, false, false),
            ("*_list", "_list", true, false, false),
            ("*_list", "*_list", true, false, false),
            ("*_list", "repos_List", false, false, false),
            ("", "", false, false, false),
            ("", "x", false, false, false),
            ("**", "**", false, false, false),
            ("**", "*x", false, false, false),
            ("**", "x", false, false, false),
            ("a*b", "a*b", false, false, false),
            ("a*b", "axb", false, false, false),
            ("*a*", "*ab", false, false, false),
            ("*a*", "bab", false, false, false),
            ("a**", "a*b", false, false, false),
            ("**a", "x*a", false, false, false),
        ];
        for &(p, name, tool, op, explicit) in table {
            assert_eq!(matches(p, name), tool, "{p:?} as a tool pattern, {name:?}");
            assert_eq!(matches_operation(p, name, false), op, "{p:?} as an operation pattern, {name:?}");
            assert_eq!(matches_operation(p, name, true), explicit, "{p:?} explicit only, {name:?}");
        }
    }

    #[test]
    fn the_loaders_refuse_what_names_nothing_or_changed_its_meaning() {
        for (p, e) in
            [("", PatternError::Empty), ("**", PatternError::Star), ("a*b", PatternError::Star), ("*a*", PatternError::Star), ("a**", PatternError::Star)]
        {
            assert_eq!(Pattern::parse(p), Err(e), "{p:?}");
            assert_eq!(Pattern::operation(p), Err(e), "{p:?}");
        }
        assert_eq!(Pattern::parse("*_list"), Ok(Pattern::Suffix("_list")));
        assert_eq!(Pattern::operation("*_list"), Err(PatternError::Suffix));
        assert_eq!(Pattern::operation("matter:a/*"), Ok(Pattern::Prefix("matter:a/")));
        assert_eq!(Pattern::operation("*"), Ok(Pattern::Any));
        assert!(PatternError::Star.to_string().contains("\"get_*\""));
    }

    /// Every pattern and name of up to four characters from `a`, `A` and `*`: what a loader
    /// takes answers as before; what changed answer is refused by that loader, and narrowed.
    #[test]
    fn what_loads_answers_as_before_and_nothing_widens() {
        let words = |n: usize| -> Vec<String> {
            let mut all = vec![String::new()];
            let mut last = vec![String::new()];
            for _ in 0..n {
                last = last.iter().flat_map(|w| ['a', 'A', '*'].map(|c| format!("{w}{c}"))).collect();
                all.extend(last.iter().cloned());
            }
            all
        };
        let names = words(4);
        for p in words(4) {
            for n in &names {
                let tool = matches(&p, n);
                assert!(!tool || old_reads_tool(&p, n), "{p:?} widened for tool {n:?}");
                if Pattern::parse(&p).is_ok() {
                    assert_eq!(tool, old_reads_tool(&p, n), "{p:?} loads as a tool pattern but answers otherwise for {n:?}");
                }
                for explicit in [false, true] {
                    let op = matches_operation(&p, n, explicit);
                    assert!(!op || old_matches_operation(&p, n, explicit), "{p:?} widened for operation {n:?}");
                    if Pattern::operation(&p).is_ok() && !(explicit && p.contains('*')) {
                        assert_eq!(op, old_matches_operation(&p, n, explicit), "{p:?} loads as an operation but answers otherwise for {n:?}");
                    }
                }
            }
        }
    }
}
