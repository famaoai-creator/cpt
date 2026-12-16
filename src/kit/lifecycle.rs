//! Reversible placement of the private folder. Never infer ownership of a shared
//! declaration, adopted grant or skill from the current manifest.
use super::{audit, fs, parse, Path, Value, DIR};
use crate::{ext, CptError};
use serde_json::json;

pub(crate) const DETACHED: &str = "detached-kits";

fn directory(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(true),
        Ok(_) => Err(format!("{} must be a real directory, not a link or file", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub(crate) fn check_install(config: &Path, name: &str) -> Result<(), String> {
    for parent in [DIR, DETACHED] {
        let base = config.join(parent);
        if directory(&base)? && directory(&base.join(name))? && parent == DETACHED {
            return Err(format!("kit {name} is detached; use cpt kit reattach {name} before reinstalling"));
        }
    }
    Ok(())
}

/// Validate every moved file against the same config gate as an individual
/// operator write. A detached directory may have changed since detachment.
fn check_files(config: &Path, from: &Path, name: &str, detach: bool, by: &str) -> Result<usize, CptError> {
    let mut pending = vec![(from.to_path_buf(), format!("{DIR}/{name}"))];
    let mut count = 0;
    while let Some((dir, relative)) = pending.pop() {
        for item in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let item = item.map_err(|e| format!("{}: {e}", dir.display()))?;
            let file = format!("{relative}/{}", item.file_name().to_str().ok_or("invalid kit file name")?);
            ext::governed_path(config, &file)?;
            let kind = item.file_type().map_err(|e| format!("{file}: {e}"))?;
            if kind.is_dir() {
                pending.push((item.path(), file));
                continue;
            }
            if !kind.is_file() {
                return Err(CptError::refused(format!("{file}: only regular kit files can move")));
            }
            let digest = crate::runtime::sha256_file(&item.path())?;
            let (old, new) = if detach { (digest.as_str(), "") } else { ("", digest.as_str()) };
            if let Some(reason) = ext::config_forbidden(config, &file, by, detach, old, new)? {
                return Err(CptError::gate(format!("{file}: {reason}")));
            }
            count += 1;
        }
    }
    Ok(count)
}

/// Caller holds the config writer lock, including across an install of the same name.
pub fn relocate(root: &Path, config: &Path, name: &str, detach: bool, by: &str) -> Result<Value, CptError> {
    if !crate::process::name_ok(name) {
        return Err(CptError::usage("invalid kit name; use cpt kit list or cpt kit list detached"));
    }
    let (src, dst, action) = if detach { (DIR, DETACHED, "detach") } else { (DETACHED, DIR, "reattach") };
    let from = config.join(src).join(name);
    let parent = config.join(dst);
    let to = parent.join(name);
    if !directory(&config.join(src))? || !directory(&from)? {
        return Err(CptError::not_found(format!("no kit at {}", from.display())));
    }
    if directory(&parent)? && directory(&to)? {
        return Err(CptError::refused(format!("{} already exists; refusing to overwrite it", to.display())));
    }
    let files = check_files(config, &from, name, detach, by)?;
    let path = from.join("kit.toml");
    let text = cpt_client::files::read_text_at_most(&path, ext::MAX_CONFIG_TEXT as u64).map_err(|e| {
        if cpt_client::files::too_large(&e).is_some() {
            CptError::refused("kit.toml exceeds 1 MiB; reduce the manifest before moving")
        } else {
            CptError::from(e.to_string())
        }
    })?;
    let k = parse(&text)?;
    if k.name != name {
        return Err(CptError::refused(format!("{}: kit name mismatch", path.display())));
    }
    let sha = audit::sha256_hex(text.as_bytes());
    let event = |stage: &str| {
        json!({"tool":"cpt kit","access":"kit","event":stage,"action":action,"kit":name,
        "version":k.version,"kit_sha256":sha,"files":files,"by":by,"allowed":true})
    };
    fs::create_dir_all(&parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    audit::append(root, &event("placement-planned")).map_err(CptError::audit_log)?;
    if let Err(e) = fs::rename(&from, &to) {
        let mut failed = event("placement-failed");
        failed["allowed"] = json!(false);
        audit::append(root, &failed).map_err(CptError::audit_log)?;
        return Err(format!("cannot {action} {name}: {e}").into());
    }
    audit::append(root, &event("placement-completed")).map_err(|e| CptError::audit_log(format!("kit moved to {}, but audit failed: {e}", to.display())))?;
    Ok(json!({"kit":name,"version":k.version,"sha256":sha,"detached":detach,"files":files,
        "shared":{"sources":k.source.keys().collect::<Vec<_>>(),"processes":k.processes,"skills":k.skills},
        "next":"Check shared references and cpt ext status before running unattended."}))
}
