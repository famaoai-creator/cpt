//! Advisory comparisons against the intake version. Never authorize, retry or
//! reject a work here. Only the comparison, never the current bytes, is reported.
use super::{Criterion, InputState, Place, Status, Work};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub fn observe(p: &Place, w: &Work) -> Option<InputState> {
    Budget::single().check(p, w)
}

/// Shared by all compartments in one operator list. A full check remains
/// available on the detail page even when the list has exhausted its budget.
pub struct Budget {
    files: usize,
    bytes: u64,
}

impl Budget {
    pub fn list() -> Self {
        Self { files: 128, bytes: 8 << 20 }
    }

    pub fn single() -> Self {
        Self { files: 1, bytes: crate::intake::DROP_BYTES }
    }

    pub fn check(&mut self, p: &Place, w: &Work) -> Option<InputState> {
        let from = w.from.as_ref()?;
        let item = from.item.as_deref()?;
        let Some(expected) = from.item_sha256.as_deref().filter(|h| cpt_client::is_sha256(h)) else {
            return Some(InputState::Unknown);
        };
        if self.files == 0 {
            return Some(InputState::Unchecked);
        }
        self.files -= 1;
        Some(self.compare(p, item, expected).unwrap_or(InputState::Unknown))
    }

    fn compare(&mut self, p: &Place, item: &str, expected: &str) -> Option<InputState> {
        let rel = cpt_client::files::plain_relative(item).ok()?;
        if !rel.starts_with(crate::life::INBOX) {
            return None;
        }
        let path = p.dir.join(rel);
        let resolved = crate::locate::locate(&path, &p.dir).ok()?;
        let crate::locate::Location::Compartment { label, label_dir, root } = resolved.location else {
            return None;
        };
        if resolved.path != path || label.compartment != p.compartment || label_dir != p.dir || root != p.root {
            return None;
        }
        let meta = match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(InputState::Missing),
            other => other.ok()?,
        };
        if !meta.is_file() || meta.len() > crate::intake::DROP_BYTES {
            return None;
        }
        if meta.len() > self.bytes {
            return Some(InputState::Unchecked);
        }
        self.bytes -= meta.len();
        let file = super::open_artifact(&path).ok()?;
        let (hash, size) = super::fingerprint_open_file(&file, &path, meta.len()).ok()?;
        let after = std::fs::symlink_metadata(&path).ok()?;
        if !after.is_file()
            || size != meta.len()
            || after.len() != meta.len()
            || meta.modified().ok()? != after.modified().ok()?
            || crate::platform::file_id(&meta) != crate::platform::file_id(&after)
            || crate::platform::file_id(&file.metadata().ok()?) != crate::platform::file_id(&after)
        {
            return None;
        }
        Some(if hash == expected { InputState::Same } else { InputState::Changed })
    }
}

/// Work IDs sharing an output path with another outstanding Work in this
/// compartment. Count each work once even if it repeats a criterion.
pub fn conflicts(works: &BTreeMap<String, Work>) -> BTreeSet<&str> {
    let mut first = BTreeMap::<&Path, &str>::new();
    let mut shared = BTreeSet::new();
    for w in works.values().filter(|w| matches!(w.status, Status::Open | Status::Delivered) && w.matter_ended.is_none()) {
        for c in &w.criteria {
            if let Criterion::Artifact(path) = c {
                if let Some(other) = first.insert(path, &w.id).filter(|other| *other != w.id) {
                    shared.insert(other);
                    shared.insert(w.id.as_str());
                }
            }
        }
    }
    shared
}
