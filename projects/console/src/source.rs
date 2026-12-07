//! Where the console reads from: the cpt binary, run as a program (never linked), in the
//! managed tree. Every answer is cpt's versioned JSON. What cpt keeps where is asked of cpt
//! (or of `cpt_client::layout`), never assumed here.

use cpt_client::layout::{LABEL_FILE, ROOT_FILE};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[derive(Debug, Clone)]
pub struct Source {
    pub exe: PathBuf,
    pub root: PathBuf,
    /// (compartment, its folder), as the labels say.
    pub compartments: Vec<(String, PathBuf)>,
    /// The grant the person gave this console at the terminal (`<id>.<secret>`): cpt takes
    /// the person's commands run with it as the person's.
    pub person: Option<String>,
}

/// The variable cpt reads the console's grant from.
pub const GRANT_ENV: &str = "CPT_CONSOLE_GRANT";

/// The cpt to run: the one named, else beside this program, else on PATH.
pub fn find_cpt(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = named {
        return if p.is_absolute() && p.is_file() {
            Ok(p.to_path_buf())
        } else {
            Err(format!(
                "--cpt {}: an absolute path to the cpt program",
                p.display()
            ))
        };
    }
    let exe = if cfg!(windows) { "cpt.exe" } else { "cpt" };
    if let Some(beside) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(exe)))
        .filter(|p| p.is_file())
    {
        return Ok(beside);
    }
    std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join(exe))
                .find(|p| p.is_file() && p.is_absolute())
        })
        .ok_or_else(|| "cpt was not found: give it (--cpt /absolute/path/cpt), or put it beside cpt-console or on PATH".into())
}

/// The managed tree: the one named, else the one `from` is in (cpt's rule, `cpt_client::layout`).
pub fn find_root(named: Option<&Path>, from: &Path) -> Result<PathBuf, String> {
    if let Some(r) = named {
        return if r.join(ROOT_FILE).is_file() {
            Ok(r.to_path_buf())
        } else {
            Err(format!("root = {}: not a managed tree", r.display()))
        };
    }
    cpt_client::layout::managed_root(from)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{} is not in a managed tree: start the console there, or set root = \"...\" in console.toml", from.display()))
}

/// Where cpt keeps the operator's configuration (the console's settings file is there).
pub fn config_folder(exe: &Path) -> Result<PathBuf, String> {
    let v = cpt_client::Cpt::new(exe)
        .call(&["ext", "files"], "cpt.ext-files/1")
        .map_err(|e| e.to_string())?;
    v.value["config"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(|| "cpt did not say where its configuration is".into())
}

/// The compartments of the tree, from their labels (one level of folders, and common).
pub fn compartments(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    for e in rd.flatten() {
        let dir = e.path();
        if !dir.is_dir() || e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(LABEL_FILE)) else {
            continue;
        };
        let Ok(t) = toml::from_str::<toml::Table>(&text) else {
            continue;
        };
        if let Some(c) = t.get("compartment").and_then(|v| v.as_str()) {
            out.push((c.to_owned(), dir));
        }
    }
    out.sort();
    out
}

impl Source {
    pub fn new(exe: PathBuf, root: PathBuf) -> Source {
        let compartments = compartments(&root);
        Source {
            exe,
            root,
            compartments,
            person: None,
        }
    }

    pub fn folder(&self, compartment: &str) -> Option<&Path> {
        self.compartments
            .iter()
            .find(|(c, _)| c == compartment)
            .map(|(_, d)| d.as_path())
    }

    pub fn client(&self, dir: Option<&Path>) -> cpt_client::Cpt {
        cpt_client::Cpt::new(&self.exe).in_dir(dir.unwrap_or(&self.root))
    }

    /// `cpt <args>` in the tree (or `dir`), answering `schema`.
    pub fn json(&self, dir: Option<&Path>, args: &[&str], schema: &str) -> Result<Value, String> {
        self.client(dir)
            .call_bounded(args, schema, 8 << 20)
            .map(|a| a.value)
            .map_err(|e| e.to_string())
    }

    /// Ask cpt for a grant for this console (`cpt console grant --pid <this>`), at the
    /// terminal the console was started from: the person is there, cpt checks it.
    pub fn ask_grant(&mut self, hours: u64) -> Result<(), String> {
        let pid = std::process::id().to_string();
        let hours = hours.to_string();
        let mut cmd = self
            .client(None)
            .command(&["console", "grant", "--pid", &pid, "--hours", &hours]);
        cmd.stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = cmd
            .output()
            .map_err(|e| format!("{}: {e}", self.exe.display()))?;
        if !out.status.success() {
            return Err(error_of(&out.stderr));
        }
        let v: Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("cpt console grant: {e}"))?;
        self.person = Some(
            v["token"]
                .as_str()
                .ok_or("cpt console grant gave no token")?
                .to_owned(),
        );
        Ok(())
    }

    /// End this console's grant (when it ends).
    pub fn end_grant(&self) {
        if let Some(t) = &self.person {
            if let Some((id, _)) = t.split_once('.') {
                let _ = self.person_run(None, &["console", "revoke", id]);
            }
        }
    }

    /// `cpt <args>` as the person, with `input` (JSON) on its standard input.
    pub fn person_send(
        &self,
        dir: Option<&Path>,
        args: &[&str],
        input: &Value,
    ) -> Result<Value, String> {
        use std::io::Write;
        let token = self.person.as_deref().ok_or(
            "this console acts for no one: start it at a terminal (cpt-console gui) to act from it",
        )?;
        let mut cmd = self.client(dir).command(args);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env(GRANT_ENV, token);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("{}: {e}", self.exe.display()))?;
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(input.to_string().as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("cpt's answer is not JSON: {e}"))
        } else {
            Err(error_of(&out.stderr))
        }
    }

    /// `cpt <args>` with `input` on its standard input, answering `schema` (not as the person).
    pub fn send(&self, args: &[&str], input: &Value, schema: &str) -> Result<Value, String> {
        self.client(None)
            .send(args, input, schema)
            .map(|a| a.value)
            .map_err(|e| e.to_string())
    }

    /// `cpt <args>` as the person (with the grant), in the tree or `dir`: cpt's answer (JSON
    /// when it gave JSON, else its text), or its error.
    pub fn person_run(&self, dir: Option<&Path>, args: &[&str]) -> Result<Value, String> {
        let token = self.person.as_deref().ok_or(
            "this console acts for no one: start it at a terminal (cpt-console gui) to act from it",
        )?;
        let mut cmd = self.client(dir).command(args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env(GRANT_ENV, token);
        let out = cmd
            .output()
            .map_err(|e| format!("{}: {e}", self.exe.display()))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let v = serde_json::from_str::<Value>(&text)
            .or_else(|_| {
                text.lines()
                    .rev()
                    .find_map(|l| serde_json::from_str::<Value>(l).ok())
                    .ok_or(())
            })
            .unwrap_or_else(|_| Value::String(text.trim().to_owned()));
        if out.status.success() {
            Ok(v)
        } else {
            Err(error_of(&out.stderr))
        }
    }

    /// `cpt <args>` that answers one JSON per line.
    pub fn lines(&self, args: &[&str], schema: &str) -> Result<Vec<Value>, String> {
        let mut cmd = self.client(None).command(args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = cmd
            .output()
            .map_err(|e| format!("{}: {e}", self.exe.display()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let msg = err
                .lines()
                .rev()
                .find_map(|l| serde_json::from_str::<Value>(l).ok())
                .and_then(|v| v["error"].as_str().map(str::to_owned));
            return Err(msg.unwrap_or_else(|| err.trim().to_owned()));
        }
        let mut v = Vec::new();
        for l in String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
        {
            let j: Value = serde_json::from_str(l)
                .map_err(|e| format!("cpt's answer is not JSON lines: {e}"))?;
            if j["schema"] != schema {
                return Err(format!("expected {schema}, cpt answered {}", j["schema"]));
            }
            v.push(j);
        }
        Ok(v)
    }
}

/// cpt's error, from what it wrote to stderr.
fn error_of(stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr);
    err.lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok())
        .and_then(|v| v["error"].as_str().map(str::to_owned))
        .unwrap_or_else(|| err.trim().trim_start_matches("cpt: ").to_owned())
}
