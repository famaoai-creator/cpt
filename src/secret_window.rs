//! One secret, typed by the person into a window of the OS's own. cpt starts the window and
//! reads what was typed itself: the program that asked cpt for it (the console) never holds
//! the value. Which window, and how it is called, is the driver's
//! (`cpt_adapter::driver::prompts`); whether the caller may ask is the command's.

use crate::error::CptError;
use crate::platform::{Locked, Os};
use cpt_adapter::driver::prompts::{self, Ended, PromptText};
use cpt_client::{run_bounded, Limits};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long one window waits for the person.
const WAIT: Duration = Duration::from_secs(300);

/// The window of this machine, held by one cpt at a time: two at once could not be told apart.
pub struct Window {
    id: &'static str,
    program: PathBuf,
    _one: Locked,
}

/// The window this machine can show, or why there is none.
pub fn open(state: &Path) -> Result<Window, CptError> {
    let path = std::env::var_os("PATH");
    let (id, program) =
        choose(Os::host(), &|p| cpt_client::platform::program(p, path.as_deref()).ok(), &|e| std::env::var_os(e).is_some_and(|v| !v.is_empty()))?;
    crate::platform::create_private_dir(state).map_err(|e| cpt_client::files::failed("create", state)(e))?;
    let one = crate::platform::try_lock_file(&state.join("secret-window.lock"))?
        .ok_or_else(|| CptError::refused("another window is already asking for a secret: answer or cancel it first"))?;
    Ok(Window { id, program, _one: one })
}

fn choose(os: Os, find: &dyn Fn(&str) -> Option<PathBuf>, env: &dyn Fn(&str) -> bool) -> Result<(&'static str, PathBuf), CptError> {
    let all = prompts::secret_prompts(os.name());
    all.iter().filter(|p| p.when_env.is_empty() || p.when_env.iter().any(|e| env(e))).find_map(|p| find(p.program).map(|f| (p.id, f))).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|p| p.program).collect();
        CptError::not_found(match names.as_slice() {
            [] => "cpt has no window for a secret on this system".to_owned(),
            n => format!("no window can be shown here: it takes a graphical session and one of {}", n.join(", ")),
        })
    })
}

impl Window {
    /// Ask with `text`: what was typed (empty: nothing), or `None` when the person cancelled.
    /// An error never holds what the window's program wrote.
    pub fn ask(&self, text: &PromptText) -> Result<Option<String>, CptError> {
        let args = prompts::secret_prompt_args(self.id, text).ok_or("the window's driver does not know it")?;
        let mut cmd = std::process::Command::new(&self.program);
        cmd.args(args);
        // Neither the console's grant nor anything else of cpt's is the window's to have.
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("CPT_")) {
            cmd.env_remove(k);
        }
        // In cpt's own process group: Ctrl-C at the terminal closes the window with cpt.
        let limits = Limits { within: Some(WAIT), stdout: crate::secrets::VALUE_MAX as u64 + 2, stderr: 4096, own_group: false };
        let ran = run_bounded(&mut cmd, None, &limits).map_err(|e| format!("the window that asks for the secret: {e}"))?;
        match prompts::secret_prompt_ended(self.id, ran.status.code(), ran.stdout, &ran.stderr) {
            Ended::Typed(v) => Ok(Some(v)),
            Ended::Cancelled => Ok(None),
            Ended::Failed => Err(format!("the window that asks for the secret gave no answer ({}, {})", self.program.display(), ran.status).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_needs_its_session_and_its_program() {
        let found = |p: &str| Some(PathBuf::from("/x").join(p.trim_start_matches('/')));
        assert_eq!(choose(Os::Linux, &found, &|e| e == "DISPLAY").unwrap().0, prompts::secret_prompts("linux")[0].id);
        assert!(choose(Os::Linux, &found, &|_| false).unwrap_err().to_string().contains("graphical session"));
        assert!(choose(Os::Darwin, &|_| None, &|_| true).is_err());
        assert!(choose(Os::Unknown, &found, &|_| true).unwrap_err().to_string().contains("no window for a secret"));
    }

    #[cfg(unix)]
    #[test]
    fn the_window_gets_no_grant_and_its_output_is_in_no_error() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("window");
        let lock = || crate::platform::try_lock_file(&d.path().join("lock")).unwrap().unwrap();
        let text = PromptText { title: "t", body: "b", ok: "o", cancel: "c" };
        let run = |script: &str| {
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
            Window { id: prompts::secret_prompts("linux")[0].id, program: program.clone(), _one: lock() }.ask(&text)
        };
        assert_eq!(run("echo tok-1").unwrap().as_deref(), Some("tok-1"));
        assert_eq!(run("exit 1").unwrap(), None);
        let e = run("echo tok-1; echo tok-1 >&2; exit 7").unwrap_err().to_string();
        assert!(!e.contains("tok-1") && e.contains("gave no answer"), "{e}");
        let group = "[ \"$(ps -o pgid= -p $$ | tr -d ' ')\" = \"$(ps -o pgid= -p $PPID | tr -d ' ')\" ] && echo same";
        assert_eq!(run(group).unwrap().as_deref(), Some("same"), "Ctrl-C reaches the window too");
        assert_eq!(run("env | grep -c '^CPT_' || true").unwrap().as_deref(), Some("0"));
    }
}
