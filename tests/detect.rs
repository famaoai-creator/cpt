//! `cpt llms`'s agent CLI discovery: what a found program is called, and whether `cpt run`
//! can start it.
use cpt::detect::{self, Kind};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A directory with one program `name` that answers `--version` with `version`.
fn bin_dir(tag: &str, name: &str, version: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cpt-detect-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join(name);
    std::fs::write(&program, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn home() -> PathBuf {
    let home = std::env::temp_dir().join(format!("cpt-detect-home-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    home
}

#[test]
fn cursor_agent_is_the_built_in_cursor_adapter_and_can_be_used() {
    let dir = bin_dir("cursor", "cursor-agent", "2026.12.04-test");
    let found = detect::agents(&home(), Some(dir.as_os_str()));
    let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["cursor"], "grok is not installed here, so it must not be reported");
    let agent = &found[0];
    assert_eq!(agent.kind, Kind::AgentCli);
    assert_eq!(agent.detail, format!("2026.12.04-test ({})", Path::new(&dir).join("cursor-agent").display()));
    assert!(agent.usable_by_cpt_run, "cpt has the cursor adapter for it");
    assert_eq!(agent.allow_name.as_deref(), Some("cursor"), "a label may allow it by that name");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn grok_is_still_listed_as_grok_when_its_own_program_is_installed() {
    let dir = bin_dir("grok", "grok", "grok 1.0-test");
    let found = detect::agents(&home(), Some(dir.as_os_str()));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "grok");
    assert!(found[0].usable_by_cpt_run);
    assert_eq!(found[0].allow_name.as_deref(), Some("grok"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The programs `cpt llms` looks for, how it asks them, and the variables no session
/// inherits are the built-in adapters' to say: an agent's program answers its adapter's
/// probe (Antigravity's `--help`), an adapter with no probe (the API's `cpt`) is not looked
/// for, and each agent's own variables are among those left out of a session.
#[test]
fn the_programs_looked_for_and_the_variables_left_out_are_the_adapters() {
    let dir = std::env::temp_dir().join(format!("cpt-detect-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["agy", "cpt"] {
        let program = dir.join(name);
        std::fs::write(&program, "#!/bin/sh\n[ \"$1\" = --help ] && echo 'usage' && exit 0\nexit 1\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let found = detect::agents(&home(), Some(dir.as_os_str()));
    assert_eq!(found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["agy"], "agy answers --help; cpt is not an agent to look for");
    let _ = std::fs::remove_dir_all(&dir);

    let inherited = cpt::run::inherited_prefixes();
    for a in cpt::adapter::all() {
        for p in a.describe().own_env {
            assert!(inherited.contains(&p), "{p}");
        }
    }
    let was = [
        "CLAUDECODE", "CLAUDE_", "CODEX_", "CPT_", "ANTHROPIC_", "OPENAI_", "AZURE_OPENAI", "AWS_", "GEMINI_", "GOOGLE_API_KEY",
        "GOOGLE_APPLICATION_CREDENTIALS", "VERTEX", "XAI_", "OPENROUTER_", "DEVIN_", "WINDSURF_", "CODEIUM_", "CURSOR_",
    ];
    let mut now = inherited.clone();
    now.sort();
    let mut was: Vec<String> = was.map(String::from).to_vec();
    was.sort();
    assert_eq!(now, was, "the same variables as when core listed them");
    assert!(!inherited.iter().any(|p| "PATH".starts_with(p.as_str()) || "HOME".starts_with(p.as_str())));
}
