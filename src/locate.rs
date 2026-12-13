//! Find which compartment a path belongs to.

use crate::label::{CompartmentId, Label, LABEL_FILE, ROOT_FILE};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Where a path sits in the compartment model.
#[derive(Debug, Clone, PartialEq, Eq)]
// A label is the large part; boxing it would touch every match for little gain.
#[allow(clippy::large_enum_variant)]
pub enum Location {
    /// Inside a labeled folder; the nearest `.label.toml` wins. Every compartment sits in a
    /// managed tree, whose root holds the audit log and the agreements.
    Compartment { label: Label, label_dir: PathBuf, root: PathBuf },
    /// Inside a managed tree (below `.cpt-root.toml`) but in no compartment.
    Unlabeled { root: PathBuf },
    /// Outside every managed tree.
    Unmanaged,
}

impl Location {
    pub fn compartment(&self) -> Option<&CompartmentId> {
        match self {
            Location::Compartment { label, .. } => Some(&label.compartment),
            _ => None,
        }
    }
    /// The managed tree this location is in, if any.
    pub fn root(&self) -> Option<&Path> {
        match self {
            Location::Compartment { root, .. } | Location::Unlabeled { root } => Some(root),
            Location::Unmanaged => None,
        }
    }
}

/// The managed root at or above `dir`, if any.
///
/// The outermost one: a root file further down is an ordinary file (a session could have
/// written it, to start a tree with its own log and agreements).
pub fn find_root(dir: &Path) -> Option<PathBuf> {
    root_candidates(dir).filter_map(Result::ok).last()
}

/// For caller evidence, distinguish an absent marker from a lookup failure.
/// The outermost marker wins even if a nested one cannot be inspected.
pub fn checked_root(dir: &Path) -> std::io::Result<Option<PathBuf>> {
    root_candidates(dir).last().transpose()
}

fn root_candidates(dir: &Path) -> impl Iterator<Item = std::io::Result<PathBuf>> + '_ {
    dir.ancestors().filter_map(|d| {
        let marker = d.join(ROOT_FILE);
        match marker.symlink_metadata() {
            Ok(meta) if meta.is_file() || (meta.is_symlink() && marker.is_file()) => Some(Ok(d.to_path_buf())),
            Ok(_) => Some(Err(std::io::Error::other(format!("{} is not a root file", marker.display())))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => Some(Err(e)),
        }
    })
}

/// A path resolved to its real location, with its place in the model.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// Real absolute path: symlinks resolved, no `.` or `..`.
    pub path: PathBuf,
    pub location: Location,
}

/// Resolve `path` (relative paths are taken from `cwd`) and find its compartment.
///
/// Paths that do not exist yet are allowed (a write may create them), but the part
/// that does not exist may not contain `..` or a dangling symlink, so it cannot point
/// anywhere other than where it appears to.
pub fn locate(path: &Path, cwd: &Path) -> Result<Resolved, crate::CptError> {
    let abs = if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) };
    let real = canonicalize_lenient(&abs)?;
    let location = find_location(&real)?;
    Ok(Resolved { path: real, location })
}

fn canonicalize_lenient(p: &Path) -> Result<PathBuf, crate::CptError> {
    let mut missing: Vec<OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        match cur.canonicalize() {
            Ok(mut real) => {
                for name in missing.iter().rev() {
                    real.push(name);
                }
                return Ok(real);
            }
            Err(_) => {
                if cur.symlink_metadata().is_ok() {
                    return Err(format!("{} is a dangling symlink", cur.display()).into());
                }
                match cur.components().next_back() {
                    Some(Component::Normal(name)) => missing.push(name.to_owned()),
                    _ => return Err(crate::CptError::refused(format!("{} cannot be resolved: a path that does not exist yet may not use '..'", p.display()))),
                }
                cur = match cur.parent() {
                    Some(parent) => parent.to_path_buf(),
                    None => return Err(format!("{} cannot be resolved", p.display()).into()),
                };
            }
        }
    }
}

fn find_location(real: &Path) -> Result<Location, String> {
    // Start at the path itself when it is a directory, otherwise at its parent.
    let start = if real.is_dir() { real } else { real.parent().unwrap_or(real) };
    let root = find_root(start);
    let read = |dir: &Path| -> Result<Label, String> {
        let label_path = dir.join(LABEL_FILE);
        let text = fs::read_to_string(&label_path).map_err(|e| format!("cannot read {}: {e}", label_path.display()))?;
        Label::for_location(&text).map_err(|e| format!("invalid {}: {e}", label_path.display()))
    };
    let Some(dir) = start.ancestors().find(|d| d.join(LABEL_FILE).is_file()) else {
        return Ok(match root {
            Some(root) => Location::Unlabeled { root },
            None => Location::Unmanaged,
        });
    };
    let label = read(dir)?;
    let root = root
        .filter(|r| dir.starts_with(r))
        .ok_or_else(|| format!("{} is not inside a managed tree; put {ROOT_FILE} above it", dir.join(LABEL_FILE).display()))?;
    if dir == root {
        // The root holds the audit log and the agreements: no compartment's session writes there.
        return Err(format!(
            "{} is at the root of the managed tree; a compartment is a folder below it. A person moves the label into one",
            dir.join(LABEL_FILE).display()
        ));
    }
    // Each label above it, up to the root, must name the one below as an inner compartment.
    let mut inner = dir;
    let mut up = dir.parent();
    while let Some(d) = up.filter(|d| d.starts_with(&root)) {
        if d.join(LABEL_FILE).is_file() {
            let outer = read(d)?;
            let rel = inner.strip_prefix(d).map_err(|e| e.to_string())?;
            if !outer.inner.iter().any(|f| Path::new(f) == rel) {
                return Err(format!(
                    "{} is inside compartment '{}', whose label does not name {} in inner; \
                     it is no compartment and nobody uses it until a person adds it there",
                    inner.join(LABEL_FILE).display(),
                    outer.compartment,
                    rel.display()
                ));
            }
            inner = d;
        }
        up = d.parent();
    }
    Ok(Location::Compartment { label, label_dir: dir.to_path_buf(), root })
}
