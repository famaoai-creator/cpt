//! What the person took away from a label since they set its frame.
//!
//! The frame is decided ahead; taking something away is decided later, and stands: a change
//! that gives it back is asked, also inside the frame (docs/development/decisions/
//! taken-away-stays-away.md). Kept beside the label's lock, where no session writes, from the
//! moment the person sets the frame until they set it again.
//!
//! Whoever narrowed the label counts as the person: nobody else has more right to have it
//! back. A label changed by hand is seen the next time it is read, against the text seen last;
//! what was both added and taken away by hand in between is not.
use crate::label::{gives, Given, Label};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Taken {
    /// The label's text as it was seen last.
    seen: String,
    items: BTreeSet<Given>,
}

impl Taken {
    /// Nothing taken away yet, from the label `text`.
    pub fn from(text: &str) -> Taken {
        Taken { seen: text.into(), items: BTreeSet::new() }
    }

    /// The label is `text` now. A text that does not parse says nothing of what it gives: the
    /// next one that does is held against the last that did.
    pub fn see(&mut self, text: &str) {
        let Ok(now) = Label::parse(text) else { return };
        if let Ok(was) = Label::parse(&self.seen) {
            self.items.extend(gives(&now, &was));
        }
        self.seen = text.into();
    }

    /// What of it a change from `before` to `after` would give back.
    pub fn back(&self, before: &str, after: &str) -> Vec<Given> {
        let (Ok(b), Ok(a)) = (Label::parse(before), Label::parse(after)) else { return Vec::new() };
        gives(&b, &a).into_iter().filter(|g| self.items.contains(g)).collect()
    }
}

/// What was given back, in words.
pub fn said(back: &[Given]) -> String {
    back.iter().map(Given::to_string).collect::<Vec<_>>().join(", ")
}

fn file(root: &Path, id: &str) -> PathBuf {
    root.join(crate::audit::AUDIT_DIR).join("label").join(format!("{id}.taken.json"))
}

/// Twice the most a label may be, as JSON may write it, and what was taken.
const MAX: u64 = 8 * crate::label::MAX_LABEL_BYTES as u64;

/// What was taken away of compartment `id`'s label (`None`: cpt has kept nothing).
pub fn of(root: &Path, id: &str) -> Result<Option<Taken>, String> {
    let path = file(root, id);
    match cpt_client::files::read_file_at_most(&path, MAX) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Start again from the label `text`: the person set the frame beside it. Under its lock.
pub fn start(root: &Path, id: &str, text: &str) -> Result<(), String> {
    write(root, id, &Taken::from(text))
}

/// cpt wrote the label: `before`, then `after`. Under the label's lock. Nothing is kept for a
/// compartment whose frame was never set; a file that cannot be read stays as it is, and the
/// frame is not used ([`super::of`]).
pub fn wrote(root: &Path, id: &str, before: &str, after: &str) -> Result<(), String> {
    let Ok(Some(mut t)) = of(root, id) else { return Ok(()) };
    t.see(before);
    t.see(after);
    write(root, id, &t)
}

fn write(root: &Path, id: &str, t: &Taken) -> Result<(), String> {
    crate::channel::write_json(&file(root, id), &serde_json::to_value(t).map_err(|e| format!("what was taken away of {id}: {e}"))?)
}
