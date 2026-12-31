//! Skills: knowledge in the form an agent loads by itself (a folder with a `SKILL.md`).
//!
//! Skills follow the knowledge rules (see [`crate::knowledge`]); there is no other place:
//!
//! | level | folder | who writes it |
//! |---|---|---|
//! | every compartment, every agent | `common/knowledge/skills/<name>/` | common's sessions; a promotion |
//! | every compartment, one agent | `common/knowledge/skills-<agent>/<name>/` | the same |
//! | one compartment, every agent | `<compartment>/knowledge/skills/<name>/` | its sessions |
//! | one compartment, one agent | `<compartment>/knowledge/skills-<agent>/<name>/` | its sessions |
//!
//! `<agent>` is the adapter's name (`claude`, `codex`, ...). A later level replaces an earlier
//! skill of the same name. A compartment's skill becomes everyone's the way a note does:
//! proposed by a session (`propose_knowledge`), promoted after a look (`cpt knowledge promote
//! <c> skills/<name>`); one that carries another compartment's information never is.
//!
//! At each launch cpt copies the skills of the session's compartment into the agent's
//! folder, where the agent reads a person's skills (the adapter names it:
//! `Describe::skills`). That folder is cpt's: sessions do not write it (they improve a skill
//! at its source, and the next launch takes it). The tags of the compartment's own skills
//! reach the session at its start (see [`crate::hook::instruction_files`]); a common skill
//! carries none, since common never passes a compartment's information on.
use crate::label::CompartmentId;
use std::fs;
use std::path::{Path, PathBuf};

/// The folder of skills inside a `knowledge/` folder; `skills-<agent>` for one agent's.
pub const DIR: &str = "skills";
/// What cpt placed in an agent's skills folder at the last launch.
pub const MANIFEST: &str = ".cpt-skills.json";
/// Most bytes one skill may hold.
const MAX_BYTES: u64 = 32 << 20;

/// One skill a launch gives the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub src: PathBuf,
    /// Where it comes from: `common` or the compartment.
    pub from: CompartmentId,
    /// Of its files' paths and contents, in order.
    pub sha256: String,
}

/// The skills folders of one `knowledge/` folder, for `agent`: everyone's, then its own.
pub fn folders(knowledge: &Path, agent: &str) -> [PathBuf; 2] {
    [knowledge.join(DIR), knowledge.join(format!("{DIR}-{agent}"))]
}

/// The skills a session of `me` (folder `dir`) run by `agent` gets, by name, and notes on the
/// ones a later level replaced. A skill holding a link, too big, or (in common) carrying a
/// compartment's information, is an error: nothing starts until a person fixes it.
pub fn for_session(root: &Path, me: &CompartmentId, dir: &Path, agent: &str) -> Result<(Vec<Skill>, Vec<String>), String> {
    let mut levels: Vec<(PathBuf, CompartmentId)> = Vec::new();
    if !me.is_common() {
        if let Some((c, d)) = crate::run::compartments(root)?.into_iter().find(|(c, _)| c.is_common()) {
            levels.extend(folders(&d.join(crate::knowledge::DIR), agent).into_iter().map(|f| (f, c.clone())));
        }
    }
    levels.extend(folders(&dir.join(crate::knowledge::DIR), agent).into_iter().map(|f| (f, me.clone())));
    let mut out: Vec<Skill> = Vec::new();
    let mut notes = Vec::new();
    for (folder, from) in levels {
        let Ok(rd) = fs::read_dir(&folder) else { continue };
        let mut found: Vec<_> = rd.flatten().collect();
        found.sort_by_key(|e| e.file_name());
        for e in found {
            let name = e.file_name().to_string_lossy().into_owned();
            let src = e.path();
            if name.starts_with('.') || !src.is_dir() || !src.join("SKILL.md").is_file() {
                continue;
            }
            if fs::symlink_metadata(&src).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!("{} is a link: a skill is a folder of its own (a person copies it in)", src.display()));
            }
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
                return Err(format!("{}: a skill's folder name is letters, digits, '-', '_' and '.'", src.display()));
            }
            let skill = read(root, &src, &name, &from)?;
            if let Some(i) = out.iter().position(|s| s.name == name) {
                notes.push(format!("{}/{} replaces {}'s", from, name, out[i].from));
                out[i] = skill;
            } else {
                out.push(skill);
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((out, notes))
}

fn read(root: &Path, src: &Path, name: &str, from: &CompartmentId) -> Result<Skill, String> {
    let (files, sha256) = fingerprint(src)?;
    if from.is_common() {
        for rel in &files {
            let p = src.join(rel);
            if crate::origin::of_path(root, &p)?.iter().any(|s| !s.owner.is_common()) {
                return Err(format!(
                    "{} in common holds information from a compartment; it is not shared through common. A person removes it or releases it",
                    p.display()
                ));
            }
        }
    }
    Ok(Skill { name: name.to_owned(), src: src.to_path_buf(), from: from.clone(), sha256 })
}

/// A skill folder's files (relative, in order) and the sha256 of their paths and contents.
/// A link inside, or more than 32 MiB, is an error.
pub fn fingerprint(src: &Path) -> Result<(Vec<PathBuf>, String), String> {
    if !src.join("SKILL.md").is_file() {
        return Err(format!("{} is no skill: it has no SKILL.md", src.display()));
    }
    let mut files = Vec::new();
    list(src, src, &mut files)?;
    files.sort();
    let mut hashed = Vec::new();
    let mut total = 0u64;
    for rel in &files {
        let p = src.join(rel);
        let bytes = fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        total += bytes.len() as u64;
        if total > MAX_BYTES {
            return Err(format!("{}: a skill holds at most {} MiB", src.display(), MAX_BYTES >> 20));
        }
        hashed.extend_from_slice(rel.to_string_lossy().as_bytes());
        hashed.push(0);
        hashed.extend_from_slice(crate::audit::sha256_hex(&bytes).as_bytes());
        hashed.push(b'\n');
    }
    Ok((files, crate::audit::sha256_hex(&hashed)))
}

/// Whether `rel` names a skill inside a knowledge folder: `skills/<name>` or
/// `skills-<agent>/<name>`.
pub fn knowledge_path_ok(rel: &str) -> bool {
    let parts: Vec<&str> = rel.trim_end_matches('/').split('/').collect();
    let named = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    parts.len() == 2 && (parts[0] == DIR || parts[0].strip_prefix(&format!("{DIR}-")).is_some_and(crate::name::ok)) && named(parts[1])
}

/// Copy a skill folder (its own files, permissions kept) to `dst`.
pub fn copy_to(src: &Path, dst: &Path) -> Result<(), String> {
    copy(src, dst)
}

/// The files under `dir`, relative to `top`. Links inside a skill are refused.
fn list(top: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for e in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
        let p = e.path();
        let t = e.file_type().map_err(|e| format!("{}: {e}", p.display()))?;
        if t.is_symlink() {
            return Err(format!("{} is a link inside a skill: a person copies the file in instead", p.display()));
        }
        if t.is_dir() {
            list(top, &p, out)?;
        } else if t.is_file() {
            out.push(p.strip_prefix(top).map_err(|e| e.to_string())?.to_path_buf());
        }
    }
    Ok(())
}

/// What a launch protects: the agent's skills folders (`dirs`, relative to its folder), whole.
pub fn protected(agent_home: &Path, dirs: &[String]) -> Vec<PathBuf> {
    dirs.iter().map(|d| agent_home.join(d.trim_end_matches('/'))).collect()
}

const RETAINED_PREFIX: &str = ".cpt-retained-";

/// Bounded metadata scan of retained directories only. Counts logical bytes, never
/// follows links and does not expose filenames. A partial count is a lower bound.
#[derive(Default, serde::Serialize)]
pub struct Retained {
    pub directories: u64,
    pub bytes: u64,
    pub incomplete: bool,
}

impl Retained {
    pub fn warning(&self) -> bool {
        self.incomplete || self.bytes >= MAX_BYTES
    }
}

pub fn retained(home: &Path) -> Retained {
    measure_retained(home, false)
}

/// Launches only need to detect the warning threshold. The full plan reports totals.
pub fn retained_for_warning(home: &Path) -> Retained {
    measure_retained(home, true)
}

fn measure_retained(home: &Path, stop_at_threshold: bool) -> Retained {
    let mut total = Retained::default();
    match fs::symlink_metadata(home) {
        Ok(m) if m.is_dir() => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return total,
        _ => return Retained { incomplete: true, ..total },
    }
    let mut pending = vec![(home.to_owned(), 0)];
    let mut left = 32768;
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            total.incomplete = true;
            continue;
        };
        for entry in entries {
            if left == 0 {
                total.incomplete = true;
                return total;
            }
            left -= 1;
            let Ok(entry) = entry else {
                total.incomplete = true;
                continue;
            };
            if depth == 0 && !entry.file_name().to_string_lossy().starts_with(RETAINED_PREFIX) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                total.incomplete = true;
                continue;
            };
            if meta.is_dir() && depth < 32 {
                total.directories += u64::from(depth == 0);
                pending.push((entry.path(), depth + 1));
            } else if depth != 0 && meta.is_file() {
                total.bytes = total.bytes.saturating_add(meta.len());
                if stop_at_threshold && total.bytes >= MAX_BYTES {
                    total.incomplete = true;
                    return total;
                }
            } else {
                total.incomplete = true;
            }
        }
    }
    total
}

/// Keep agent-generated directories outside skill discovery, without loading or
/// deleting their contents. Each move has a private, unique destination.
pub fn place_for_launch(plan: &crate::run::Plan) -> Result<Vec<PathBuf>, String> {
    let Some(name) = plan.adapter.generated_skill_dir() else {
        place(&plan.skills, &plan.agent_home, &plan.skill_dirs, &plan.dir)?;
        return Ok(Vec::new());
    };
    let mut moved = Vec::new();
    fs::create_dir_all(&plan.agent_home).map_err(cpt_client::files::failed("create", &plan.agent_home))?;
    if !fs::symlink_metadata(&plan.agent_home).map_err(cpt_client::files::failed("inspect", &plan.agent_home))?.is_dir() {
        return Err("expected a real agent directory".into());
    }
    let _guard = crate::platform::lock_file(&plan.agent_home.join(".cpt-skill-placement.lock"))?;

    if !name.strip_prefix('.').is_some_and(crate::name::ok) {
        return Err("invalid generated skill directory".into());
    }
    'folders: for root in protected(&plan.agent_home, &plan.skill_dirs) {
        let source = root.join(name);
        for dir in [&root, &source] {
            match fs::symlink_metadata(dir) {
                Ok(m) if m.is_dir() => (),
                Ok(_) => return Err(format!("expected a real directory at {}", dir.display())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue 'folders,
                Err(e) => return Err(cpt_client::files::failed("inspect", dir)(e)),
            }
        }
        let dst = tempfile::Builder::new()
            .prefix(RETAINED_PREFIX)
            .tempdir_in(&plan.agent_home)
            .map_err(cpt_client::files::failed("create retention folder in", &plan.agent_home))?
            .keep()
            .join(name);
        fs::rename(&source, &dst).map_err(|e| format!("cannot isolate generated skills: {e}"))?;
        moved.push(dst);
    }
    place(&plan.skills, &plan.agent_home, &plan.skill_dirs, &plan.dir)?;
    Ok(moved)
}

/// Put the skills in each skills folder of the agent's folder, in place of the last launch's.
/// Anything there cpt did not put (a skill written there before cpt managed the folder) stops
/// the launch: the answer says where it belongs, so that nothing is deleted unseen.
pub fn place(skills: &[Skill], agent_home: &Path, dirs: &[String], own: &Path) -> Result<(), String> {
    for d in dirs {
        let root = agent_home.join(d.trim_end_matches('/'));
        let manifest = root.join(MANIFEST);
        let before: Vec<String> = fs::read_to_string(&manifest).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if let Ok(rd) = fs::read_dir(&root) {
            let strange: Vec<String> =
                rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != MANIFEST && !before.contains(n)).collect();
            if !strange.is_empty() {
                return Err(format!(
                    "{} holds {} that cpt did not put there; a person moves each skill to {} (or removes it), then starts again",
                    root.display(),
                    strange.join(", "),
                    own.join(crate::knowledge::DIR).join(DIR).display()
                ));
            }
        }
        for old in &before {
            let p = root.join(old);
            if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                fs::remove_dir_all(&p).map_err(|e| format!("cannot remove {}: {e}", p.display()))?;
            } else if p.exists() || p.is_symlink() {
                fs::remove_file(&p).map_err(|e| format!("cannot remove {}: {e}", p.display()))?;
            }
        }
        fs::create_dir_all(&root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
        for s in skills {
            copy(&s.src, &root.join(&s.name))?;
        }
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        fs::write(&manifest, serde_json::to_string(&names).map_err(|e| e.to_string())?).map_err(|e| format!("cannot write {}: {e}", manifest.display()))?;
    }
    Ok(())
}

fn copy(src: &Path, dst: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    list(src, src, &mut files)?;
    fs::create_dir_all(dst).map_err(|e| format!("cannot create {}: {e}", dst.display()))?;
    for rel in files {
        let (from, to) = (src.join(&rel), dst.join(&rel));
        if let Some(d) = to.parent() {
            fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
        }
        // fs::copy keeps the permissions: a skill's scripts stay runnable.
        fs::copy(&from, &to).map_err(|e| format!("cannot copy {} to {}: {e}", from.display(), to.display()))?;
    }
    Ok(())
}
