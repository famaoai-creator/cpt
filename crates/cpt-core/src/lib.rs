//! Pure rules. The host authenticates the caller, resolves labels and records decisions.
#![forbid(unsafe_code)]
use std::collections::BTreeSet;

/// Unmanaged inputs add no restriction. A managed label with no destinations denies all.
pub fn intersection<'a>(labels: impl IntoIterator<Item = &'a [String]>) -> Option<BTreeSet<String>> {
    let mut labels = labels.into_iter();
    let mut common: BTreeSet<_> = labels.next()?.iter().cloned().collect();
    for label in labels {
        let next: BTreeSet<_> = label.iter().collect();
        common.retain(|name| next.contains(name));
    }
    Some(common)
}

/// Operations newly eligible for delegation require an explicit name, even under wildcard rules.
pub fn matches_operation(pattern: &str, operation: &str, explicit_only: bool) -> bool {
    pattern == operation || (!explicit_only && pattern.strip_suffix('*').is_some_and(|p| operation.starts_with(p)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_owner_limits_the_result() {
        let a = ["local".to_owned(), "web".to_owned()];
        let b = ["local".to_owned()];
        assert_eq!(intersection([]), None);
        assert_eq!(intersection([a.as_slice(), b.as_slice()]), Some(BTreeSet::from(b)));
        assert_eq!(intersection([a.as_slice(), &[]]), Some(BTreeSet::new()));
    }
    #[test]
    fn wildcards_never_expand_existing_grants() {
        assert!(!matches_operation("*", "made", true));
        assert!(!matches_operation("not-*", "not-made", true));
        assert!(matches_operation("made", "made", true));
        assert!(matches_operation("matter:a/*", "matter:a/1", false));
    }
}
