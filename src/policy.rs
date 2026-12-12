//! Combine the labels of several inputs into the one rule that satisfies them all: the
//! connections every one of them allows.

use crate::label::{CompartmentId, Label};
use crate::locate::{Location, Resolved};
use crate::origin::Origin;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Merged {
    /// The connections every labeled input allows (the intersection of their `allow`);
    /// `None` when no input is labeled, which constrains nothing.
    pub allow: Option<BTreeSet<String>>,
    /// Compartments whose data is in the inputs, including compartments whose information
    /// an input was derived from.
    pub compartments: BTreeSet<CompartmentId>,
    /// Inputs outside every managed tree; they add no constraint.
    pub unmanaged: usize,
    /// Other compartments' information the inputs carry (see [`crate::origin`]).
    #[serde(skip_serializing_if = "Origin::is_empty")]
    pub derived_from: Origin,
}

/// The connections every input allows. An unlabeled input inside a managed tree is an error, not "no constraint".
///
/// This looks at the inputs' own labels only. [`merge_traced`] also applies the labels of
/// the compartments an input was derived from.
pub fn merge(inputs: &[Resolved]) -> Result<Merged, crate::CptError> {
    let mut labels = Vec::new();
    let mut unmanaged = 0;
    for input in inputs {
        match &input.location {
            Location::Unmanaged => unmanaged += 1,
            Location::Unlabeled { .. } => {
                return Err(crate::CptError::not_found(format!("{} is in a managed tree but in no compartment", input.path.display())))
            }
            Location::Compartment { label, .. } => labels.push(label.clone()),
        }
    }
    Ok(fold(&labels, unmanaged, Origin::new()))
}

/// Like [`merge`], and an input derived from another compartment's information (recorded in
/// the audit log) also has to satisfy that compartment's label. If the owner's label cannot
/// be found, this is an error.
pub fn merge_traced(inputs: &[Resolved]) -> Result<Merged, String> {
    let base = merge(inputs)?;
    let mut labels = Vec::new();
    let mut origin = Origin::new();
    for input in inputs {
        let Location::Compartment { label, root, .. } = &input.location else { continue };
        labels.push(label.clone());
        let found = crate::origin::of_path(root, &input.path)?;
        labels.extend(owner_labels(root, &found)?);
        origin.extend(found);
    }
    Ok(fold(&labels, base.unmanaged, origin))
}

/// File policies and live connections resolve the same current owner labels.
fn owner_labels(root: &std::path::Path, origin: &Origin) -> Result<Vec<Label>, String> {
    if origin.is_empty() {
        return Ok(Vec::new());
    }
    let mut all = crate::run::discover_compartments(root, std::convert::identity)?;
    origin
        .iter()
        .map(|s| &s.owner)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|owner| all.remove(owner).map(|(_, label)| label).ok_or_else(|| format!("data came from '{owner}', whose folder is gone")))
        .collect()
}

/// A connector may carry any data previously seen by the run. Hosted calls
/// also send their arguments through the sign-in provider.
pub(crate) fn check_session_destinations(root: &std::path::Path, key: &str, names: &[&str]) -> Result<(), String> {
    let origin = crate::origin::of_session(root, key)?;
    for owner in owner_labels(root, &origin)? {
        for name in names {
            if !owner.allow.iter().any(|n| crate::label::covers(n, name)) {
                return Err(format!("session carries data from '{}', which does not allow '{name}'. Use a connection allowed by every owner or start a clean session without that data",owner.compartment));
            }
        }
    }
    Ok(())
}

fn fold(labels: &[Label], unmanaged: usize, derived_from: Origin) -> Merged {
    let allow = cpt_core::intersection(labels.iter().map(|l| l.allow.as_slice()));
    let compartments = labels.iter().map(|l| l.compartment.clone()).collect();
    Merged { allow, compartments, unmanaged, derived_from }
}

impl Merged {
    /// May data covered by this rule go to `name`?
    pub fn allows(&self, name: &str) -> bool {
        self.allow.as_ref().is_none_or(|a| a.contains(name))
    }
}
