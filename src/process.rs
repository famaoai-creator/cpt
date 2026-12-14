//! The host loads pinned process files. Declaration semantics belong to cpt-work.
pub use cpt_work::process::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A label's use of a declaration: `[process.<name>] file = "<file>" sha256 = "..."`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Use {
    pub file: String,
    pub sha256: String,
    /// A candidate of the next version, pinned beside the one in use: every tick replays it
    /// over the matters and records where it would have gone another way (nothing it says
    /// is done). When it has been right long enough, the person pins it as the one in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Pin>,
}

/// A declaration file in the operator's processes folder, pinned by its hash.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub file: String,
    pub sha256: String,
}

impl Pin {
    pub fn as_use(&self) -> Use {
        Use { file: self.file.clone(), sha256: self.sha256.clone(), shadow: None }
    }
}

impl Use {
    /// Its pins are kept lowercase ([`cpt_client::sha256_pin`]).
    pub fn check(&mut self, name: &str) -> Result<(), String> {
        let bad = |why: &str| Err(format!("process '{name}': {why}"));
        if !name_ok(name) {
            return bad("its name: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63");
        }
        let p = Path::new(&self.file);
        if self.file.is_empty() || p.is_absolute() || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return bad("file is a name in the operator's processes folder, without '..'");
        }
        match cpt_client::sha256_pin(&self.sha256) {
            Some(pin) => self.sha256 = pin,
            None => return bad("sha256 pins the declaration (64 hex digits; cpt process check prints it)"),
        }
        if let Some(s) = &mut self.shadow {
            let mut u = s.as_use();
            u.check(name).map_err(|e| format!("{e} (its shadow)"))?;
            s.sha256 = u.sha256;
        }
        Ok(())
    }

    pub fn path(&self, config: &Path) -> PathBuf {
        config.join(DIR).join(&self.file)
    }

    /// The declaration, if the file is the one pinned.
    pub fn load(&self, config: &Path, name: &str) -> Result<(Process, String), String> {
        let path = self.path(config);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("process '{name}': {}: {e}", path.display()))?;
        let sha = crate::audit::sha256_hex(text.as_bytes());
        if !sha.eq_ignore_ascii_case(&self.sha256) {
            return Err(format!(
                "process '{name}': {} changed since the label pinned it (sha256 {sha}); a person checks it and pins the new one",
                path.display()
            ));
        }
        let p = Process::parse(&text).map_err(|e| format!("process '{name}': {e}"))?;
        if p.name != name {
            return Err(format!("process '{name}': the file declares {:?}", p.name));
        }
        Ok((p, sha))
    }
}
