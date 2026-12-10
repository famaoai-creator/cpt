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
        if found.is_empty() {
            continue;
        }
        let all = crate::run::compartments(root)?;
        for s in &found {
            let (_, dir) =
                all.iter().find(|(id, _)| id == &s.owner).ok_or_else(|| format!("{} came from '{}', whose folder is gone", input.path.display(), s.owner))?;
            let text =
                std::fs::read_to_string(dir.join(crate::label::LABEL_FILE)).map_err(|e| format!("{}: {e}", dir.join(crate::label::LABEL_FILE).display()))?;
            labels.push(Label::parse(&text)?);
        }
        origin.extend(found);
    }
    Ok(fold(&labels, base.unmanaged, origin))
}

fn fold(labels: &[Label], unmanaged: usize, derived_from: Origin) -> Merged {
    let mut allow: Option<BTreeSet<String>> = None;
    let mut compartments = BTreeSet::new();
    for label in labels {
        let own: BTreeSet<String> = label.allow.iter().cloned().collect();
        allow = Some(match allow {
            None => own,
            Some(a) => a.intersection(&own).cloned().collect(),
        });
        compartments.insert(label.compartment.clone());
    }
    Merged { allow, compartments, unmanaged, derived_from }
}

impl Merged {
    /// May data covered by this rule go to `name`?
    pub fn allows(&self, name: &str) -> bool {
        self.allow.as_ref().is_none_or(|a| a.contains(name))
    }
}
