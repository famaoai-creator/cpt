//! Where cpt's managed trees are, by cpt's own rule, without calling cpt (a gate, called
//! inside sessions' tool calls, cannot). `tests/client.rs` checks it against `cpt which`.
use super::{err, Error};
use std::path::{Path, PathBuf};

/// The file at a managed tree's root.
pub const ROOT_FILE: &str = ".cpt-root.toml";
/// The file of a compartment.
pub const LABEL_FILE: &str = ".label.toml";

fn start(path: &Path) -> Result<PathBuf, Error> {
    let real = path.canonicalize().map_err(|e| err("usage", format!("{}: {e}", path.display())))?;
    Ok(if real.is_dir() { real } else { real.parent().map(Path::to_path_buf).unwrap_or(real) })
}

/// The managed tree `path` (which exists) is in: the outermost `.cpt-root.toml` at or
/// above it. A root file further down is an ordinary file.
pub fn managed_root(path: &Path) -> Result<Option<PathBuf>, Error> {
    Ok(start(path)?.ancestors().filter(|d| d.join(ROOT_FILE).is_file()).last().map(Path::to_path_buf))
}

/// Whether `path` is somewhere cpt rules: in a managed tree, or under a label (a label
/// outside a tree is still cpt's — an error to cpt, never an operator's folder). An
/// operator's journal or database belongs where this is false.
pub fn ruled_by_cpt(path: &Path) -> Result<bool, Error> {
    let s = start(path)?;
    Ok(managed_root(&s)?.is_some() || s.ancestors().any(|d| d.join(LABEL_FILE).is_file()))
}

/// Whether `root` is a managed tree's root (the outermost one).
pub fn is_managed_root(root: &Path) -> Result<bool, Error> {
    let real = root.canonicalize().map_err(|e| err("usage", format!("{}: {e}", root.display())))?;
    Ok(managed_root(&real)?.as_deref() == Some(real.as_path()))
}
