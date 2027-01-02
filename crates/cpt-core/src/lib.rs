//! Pure rules. The host authenticates the caller, resolves labels and records decisions.
//!
//! `no_std` with `alloc`: the compiler, not a test, keeps the file system, processes and the
//! clock out. Tests link `std` for the harness only.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::collections::BTreeSet;
use alloc::string::String;

pub mod actor;
pub mod carried;
pub mod clock;
pub mod endpoint;
pub mod expiry;
pub mod pattern;
pub mod recording;
pub use pattern::matches_operation;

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

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::borrow::ToOwned;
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
