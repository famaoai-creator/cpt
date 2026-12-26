//! What a hold (`cpt hold list`) means for a program that shows or tells a compartment's
//! state, rather than acting in it.

/// Whether a hold on `scope` quiets `compartment`: every hold at once (`all`), the
/// compartment itself, or its desk (`ext:desk/<compartment>`, or something in it).
pub fn quiets(scope: &str, compartment: &str) -> bool {
    let desk = scope.strip_prefix("ext:desk/").and_then(|rest| rest.strip_prefix(compartment));
    scope == "all"
        || scope.strip_prefix("compartment:") == Some(compartment)
        || desk.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        || scope.strip_prefix(compartment).is_some_and(|rest| rest.starts_with(':'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hold_quiets_its_compartment_and_not_one_whose_name_it_starts_with() {
        for scope in ["all", "compartment:acme", "ext:desk/acme", "ext:desk/acme/t1", "acme:x"] {
            assert!(super::quiets(scope, "acme"), "{scope}");
        }
        for scope in ["compartment:acme-2", "ext:desk/acme-2", "ext:desk/acme-2/t1", "acme-2:x", "loop:acme"] {
            assert!(!super::quiets(scope, "acme"), "{scope}");
        }
    }
}
