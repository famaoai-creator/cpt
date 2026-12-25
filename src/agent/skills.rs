//! The skills cpt placed for the session, as `cpt agent` says them to the model.

use super::READ_LIMIT;
use crate::adapter::builtin::api::SKILLS;
use std::path::{Path, PathBuf};

/// The skills given whole in the instructions, in bytes; past it a skill is named with where to
/// read it.
const SKILLS_WHOLE: usize = 48 * 1024;

/// The session's skills for the instructions: whole while they fit (a kit's role has one or
/// two), then by name, description and file. cpt placed them at this launch (`skills::place`).
pub(super) fn skills_of(home: &Path) -> String {
    let mut found: Vec<PathBuf> =
        std::fs::read_dir(home.join(SKILLS)).into_iter().flatten().flatten().map(|e| e.path().join("SKILL.md")).filter(|p| p.is_file()).collect();
    found.sort();
    let mut out = String::new();
    let mut whole = 0;
    for p in found {
        // One too long to read here, or not text, is still named, for the Read tool to say why.
        let text = cpt_client::files::read_text_at_most(&p, READ_LIMIT as u64).unwrap_or_default();
        let name = p.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        if !text.is_empty() && whole + text.len() <= SKILLS_WHOLE {
            whole += text.len();
            out.push_str(&format!("\n\n## {name}\n{}", text.trim()));
        } else {
            let about = text.lines().find_map(|l| l.strip_prefix("description:")).unwrap_or_default().trim().chars().take(1024).collect::<String>();
            out.push_str(&format!("\n\n## {name}\n{about}\nRead {} before doing this.", p.display()));
        }
    }
    if out.is_empty() {
        out
    } else {
        format!("\n\n# Skills\nHow work of a kind is done here. When a task is of that kind, follow its skill.{out}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_are_given_whole_until_they_are_too_long() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(skills_of(d.path()), "");
        for (name, body) in [("a-clerk", "Write slips.".to_owned()), ("b-long", "x".repeat(SKILLS_WHOLE)), ("c-check", "Read slips.".to_owned())] {
            let dir = d.path().join(SKILLS).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: About {name}\n---\n{body}\n")).unwrap();
        }
        let said = skills_of(d.path());
        assert!(said.contains("Write slips.") && said.contains("Read slips."), "{said}");
        assert!(!said.contains("xxxx") && said.contains("About b-long\nRead ") && said.contains("b-long"), "{said}");
    }
}
