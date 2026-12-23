//! "What do you want done?" from the page: `cpt do`, asked in two steps. The plan is only
//! read; the one the person said yes to is done as the person (with this console's grant),
//! by its sha256, and its work is then handed to its agent without the page waiting for it.

use crate::Console;
use serde::Deserialize;
use serde_json::Value;
use std::path::PathBuf;

/// The most words the page passes on (a longer text is a file).
const MAX_WORDS: usize = 16 << 10;

/// What the page asks: one line of JSON, then the file's bytes when there is one.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    #[serde(default)]
    pub what: String,
    pub locale: Option<String>,
    pub task: Option<String>,
    pub compartment: Option<String>,
    pub llm: Option<String>,
    /// The file's name.
    pub file: Option<String>,
    /// The sha256 of the plan the person said yes to.
    pub apply: Option<String>,
}

pub fn request(body: &[u8]) -> Result<(Ask, &[u8]), String> {
    let at = body.iter().position(|b| *b == b'\n').unwrap_or(body.len());
    let a: Ask = serde_json::from_slice(&body[..at]).map_err(|e| format!("the first line is not the request: {e}"))?;
    if a.what.len() > MAX_WORDS {
        return Err(format!("the words are at most {} KiB: give a longer text as a file", MAX_WORDS >> 10));
    }
    Ok((a, body.get(at + 1..).unwrap_or_default()))
}

/// The file given, in a private folder of its own while cpt reads it.
struct Held(PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(c: &Console, a: &Ask, bytes: &[u8]) -> Result<Value, String> {
    let mut args = vec!["do", "--json", "--lang", if a.locale.as_deref() == Some("en") { "en" } else { "ja" }, "--what", &a.what];
    for (flag, v) in [("--task", &a.task), ("--compartment", &a.compartment), ("--llm", &a.llm)] {
        if let Some(v) = v {
            args.extend([flag, v]);
        }
    }
    let (_held, path);
    if let Some(name) = &a.file {
        let plain = !name.is_empty() && name.len() <= 240 && !name.starts_with('.') && !name.chars().any(|ch| ch.is_control() || "/\\:".contains(ch));
        if !plain {
            return Err("file: a plain file name".into());
        }
        let dir = cpt_client::platform::fresh_private_dir("cpt-console-do").map_err(|e| e.to_string())?;
        path = dir.join(name).to_string_lossy().into_owned();
        _held = Held(dir);
        std::fs::write(&path, bytes).map_err(|e| format!("{name}: {e}"))?;
        args.extend(["--file", &path]);
    }
    match &a.apply {
        Some(sha) => {
            args.extend(["--no-run", "--apply", sha]);
            c.source.person_run(None, &args)
        }
        None => c.source.json(None, &args, "cpt.do/1"),
    }
}

/// What cpt would do for it, or what it has to know first (`cpt.do/1`).
pub fn plan(c: &Console, a: &Ask, bytes: &[u8]) -> Result<Value, String> {
    run(c, a, bytes)
}

/// Do the plan the person said yes to; the works it opened go to their agents meanwhile.
pub fn start(c: &Console, a: &Ask, bytes: &[u8]) -> Result<Value, String> {
    let v = run(c, a, bytes)?;
    let compartment = v["compartment"].as_str().unwrap_or_default().to_owned();
    let due: Vec<String> =
        v["works"].as_array().into_iter().flatten().filter(|w| w["due"] == true).filter_map(|w| w["work"].as_str().map(str::to_owned)).collect();
    if !due.is_empty() {
        let source = c.source.clone();
        std::thread::spawn(move || {
            let mut args = vec!["work", "run", "--compartment", &compartment];
            args.extend(due.iter().map(String::as_str));
            // How it went is the work's own record (its status, the audit log), which the
            // page's panels show.
            if let Err(e) = source.person_run(None, &args) {
                eprintln!("cpt-console: {compartment}: {e}");
            }
        });
    }
    Ok(v)
}
