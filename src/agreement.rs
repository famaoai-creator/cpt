//! Agreements: the only configurable way across compartments.
//!
//! `.cpt-agreements.toml` at the managed root lists what one compartment lets another read,
//! for example under an NDA between group compartments:
//!
//! ```toml
//! [[agreement]]
//! id = "nda-2026-ab"          # the contract's own reference
//! owner = "company-a"         # whose information it is
//! reader = "company-b"        # who may read it
//! path = "to-b"               # folder inside the owner's compartment; "." for all of it
//! until = "2027-03-31"        # last day it applies (UTC), inclusive; omit for no end
//! backup = true               # the owner lets the reader back it up; false forbids it;
//!                             # omit to leave it to the reader person's claim (see crate::backup)
//! ```
//!
//! An agreement grants reading only. Nothing grants writing into another compartment,
//! and no agreement reaches `common` (it is readable anyway).

use crate::clock;
use crate::label::CompartmentId;
use serde::Deserialize;
use std::fs;
use std::path::{Component, Path, PathBuf};

mod link;
pub use link::Link;
pub const AGREEMENTS_FILE: &str = ".cpt-agreements.toml";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agreement {
    pub id: String,
    pub owner: CompartmentId,
    pub reader: CompartmentId,
    pub path: PathBuf,
    #[serde(default)]
    pub until: Option<String>,
    /// The owner's word on the reader's backups: `true` lets them in, `false` keeps them out;
    /// absent, the reader person's claim decides (see [`crate::backup`]).
    #[serde(default)]
    pub backup: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgreementsFile {
    #[serde(default, rename = "agreement")]
    agreements: Vec<Agreement>,
}

impl Agreement {
    fn validate(&self) -> Result<(), String> {
        let bad = |why: &str| Err(format!("agreement {:?}: {why}", self.id));
        if self.id.trim().is_empty() {
            return bad("id is empty");
        }
        if self.owner == self.reader {
            return bad("owner and reader are the same compartment");
        }
        if self.reader.is_common() {
            // common is read by every compartment: what it receives would reach them all.
            return bad("common cannot be a reader: every compartment reads common, so the information would reach them all");
        }
        if self.path.is_absolute() || self.path.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            return bad("path must be relative to the owner's folder, without '..'");
        }
        if let Some(u) = &self.until {
            if !clock::is_date(u) {
                return bad("until must be YYYY-MM-DD");
            }
        }
        Ok(())
    }

    /// In force on `today` (`YYYY-MM-DD`).
    pub fn in_force(&self, today: &str) -> bool {
        cpt_core::expiry::within(self.until.as_deref(), today)
    }

    /// Does this agreement cover `target` in the owner's folder `owner_dir`? Both are real
    /// paths (symlinks resolved). The granted folder is joined *without* resolving it, so if
    /// someone replaces it with a link (to the whole compartment, say), no real path lies
    /// under it and the agreement covers nothing. Resolving it here would widen the grant.
    pub fn covers(&self, owner_dir: &Path, target: &Path) -> bool {
        let mut granted = owner_dir.to_path_buf();
        for c in self.path.components() {
            if let Component::Normal(name) = c {
                granted.push(name);
            }
        }
        target.starts_with(&granted)
    }
}

/// Load the agreements of a managed tree. A missing file means none; a broken file is an error.
pub fn load(root: &Path) -> Result<Vec<Agreement>, String> {
    let p = root.join(AGREEMENTS_FILE);
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", p.display())),
    };
    parse(&text)
}

fn parse(text: &str) -> Result<Vec<Agreement>, String> {
    let file: AgreementsFile = toml::from_str(text).map_err(|e| format!("invalid {AGREEMENTS_FILE}: {e}"))?;
    for a in &file.agreements {
        a.validate()?;
    }
    Ok(file.agreements)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_until(until: Option<&str>) -> Agreement {
        let text = format!(
            "[[agreement]]\nid = \"nda\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \".\"\n{}",
            until.map(|u| format!("until = \"{u}\"\n")).unwrap_or_default()
        );
        toml::from_str::<AgreementsFile>(&text).unwrap().agreements.remove(0)
    }

    #[test]
    fn an_agreement_is_in_force_through_its_last_day_and_without_one_for_ever() {
        let a = with_until(Some("2027-03-31"));
        assert!(a.in_force("2027-03-30"));
        assert!(a.in_force("2027-03-31"), "the last day is included");
        assert!(!a.in_force("2027-04-01"));
        assert!(with_until(None).in_force("2999-12-31"));
    }
}
