//! Where the console reads from: the cpt binary, run as a program (never linked), in the
//! managed tree. Every answer is cpt's versioned JSON. What cpt keeps where is asked of cpt
//! (or of `cpt_client::layout`), never assumed here.

use cpt_client::env::CONSOLE_GRANT;
use cpt_client::layout::ROOT_FILE;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};

type Reads = std::collections::HashMap<(Option<PathBuf>, Vec<String>), Arc<OnceLock<Result<Value, String>>>>;

/// What cpt answered during one refresh of a page. Its panels ask cpt many of the same
/// questions at the same moment; each is asked once. Every answer is from after the refresh
/// began, so sharing it shows nothing older than the refresh itself.
#[derive(Debug, Default)]
pub struct Refresh(Mutex<Reads>);

impl Refresh {
    fn read(&self, dir: Option<&Path>, args: &[&str], ask: impl FnOnce() -> Result<Value, String>) -> Result<Value, String> {
        let key = (dir.map(Path::to_path_buf), args.iter().map(|a| a.to_string()).collect());
        let cell = self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
        // Asked outside the map's lock: only those who ask the same wait for it.
        cell.get_or_init(ask).clone()
    }
}

#[derive(Debug, Clone)]
pub struct Source {
    pub exe: PathBuf,
    pub root: PathBuf,
    /// (compartment, its folder), as the labels say.
    pub compartments: Vec<(String, PathBuf)>,
    /// The grant the person gave this console at the terminal (`<id>.<secret>`): cpt takes
    /// the person's commands run with it as the person's.
    pub person: Option<String>,
    /// When that grant ends (Unix seconds), as cpt said.
    pub person_until: Option<u64>,
    /// The page refresh this reads for, if it reads for one: only what is read is shared.
    pub refresh: Option<Arc<Refresh>>,
}

/// The cpt to run: the one named, else beside this program, else on PATH.
pub fn find_cpt(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = named {
        return if p.is_absolute() && p.is_file() { Ok(p.to_path_buf()) } else { Err(format!("--cpt {}: an absolute path to the cpt program", p.display())) };
    }
    let exe = if cfg!(windows) { "cpt.exe" } else { "cpt" };
    if let Some(beside) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(exe))).filter(|p| p.is_file()) {
        return Ok(beside);
    }
    std::env::var_os("PATH").and_then(|p| cpt_client::platform::find_on(exe, &p)).ok_or_else(|| {
        format!("cpt was not found: give it (--cpt /absolute/path/cpt), or put it beside cpt-console or on PATH ({})", cpt_client::platform::SEARCHED)
    })
}

/// The managed tree: the one named, else the one `from` is in (cpt's rule, `cpt_client::layout`).
pub fn find_root(named: Option<&Path>, from: &Path) -> Result<PathBuf, String> {
    if let Some(r) = named {
        return if r.join(ROOT_FILE).is_file() { Ok(r.to_path_buf()) } else { Err(format!("root = {}: not a managed tree", r.display())) };
    }
    cpt_client::layout::managed_root(from)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{} is not in a managed tree: start the console there, or set root = \"...\" in console.toml", from.display()))
}

/// Where cpt keeps the operator's configuration (the console's settings file is there).
pub fn config_folder(exe: &Path) -> Result<PathBuf, String> {
    let v = cpt_client::Cpt::new(exe).call(&["ext", "files"], "cpt.ext-files/1").map_err(|e| e.to_string())?;
    v.value["config"].as_str().map(PathBuf::from).ok_or_else(|| "cpt did not say where its configuration is".into())
}

/// The compartments of the tree, as cpt reads its labels (`cpt label show`): every labeled
/// folder of the tree, by name; and why labels do not work with this configuration, in cpt's
/// words. Empty when cpt cannot say (the console shows no compartment rather than one it
/// guessed).
pub fn labels(exe: &Path, root: &Path) -> (Vec<(String, PathBuf)>, Vec<String>) {
    let Ok(answer) = cpt_client::Cpt::new(exe).in_dir(root).call_bounded(&["label", "show"], "cpt.labels/1", 16 << 20) else {
        return Default::default();
    };
    let items = answer.value["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut out: Vec<(String, PathBuf)> =
        items.iter().filter_map(|l| Some((l["compartment"].as_str()?.to_owned(), PathBuf::from(l["folder"].as_str()?)))).collect();
    out.sort();
    (out, items.iter().filter_map(|l| l["blocked"].as_str().map(str::to_owned)).collect())
}

impl Source {
    pub fn folder(&self, compartment: &str) -> Option<&Path> {
        self.compartments.iter().find(|(c, _)| c == compartment).map(|(_, d)| d.as_path())
    }

    pub fn client(&self, dir: Option<&Path>) -> cpt_client::Cpt {
        cpt_client::Cpt::new(&self.exe).in_dir(dir.unwrap_or(&self.root))
    }

    /// `cpt <args>` in the tree (or `dir`), answering `schema`.
    pub fn json(&self, dir: Option<&Path>, args: &[&str], schema: &str) -> Result<Value, String> {
        let ask = || self.client(dir).call_bounded(args, schema, 8 << 20).map(|a| a.value).map_err(|e| e.to_string());
        match &self.refresh {
            Some(r) => r.read(dir, args, ask),
            None => ask(),
        }
    }

    /// Ask cpt for a grant for this console (`cpt console grant --pid <this>`), at the
    /// terminal the console was started from: the person is there, cpt checks it.
    pub fn ask_grant(&mut self, hours: u64) -> Result<(), String> {
        let pid = std::process::id().to_string();
        let hours = hours.to_string();
        let mut cmd = self.client(None).command(&["console", "grant", "--pid", &pid, "--hours", &hours]);
        cmd.stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = cmd.output().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        if !out.status.success() {
            return Err(error_of(&out.stderr));
        }
        let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cpt console grant: {e}"))?;
        self.person = Some(v["token"].as_str().ok_or("cpt console grant gave no token")?.to_owned());
        self.person_until = v["expires"].as_u64();
        Ok(())
    }

    /// Whether this console acts for the person now: they gave it a grant, and it has not
    /// ended. cpt decides at each command; this is what the page says and offers.
    pub fn acts(&self) -> bool {
        self.person.is_some() && !self.ended()
    }

    /// Whether the grant it had is over.
    pub fn ended(&self) -> bool {
        self.person_until.is_some_and(|t| u64::try_from(cpt_client::now_unix()).unwrap_or(u64::MAX) >= t)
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
    pub fn person_send(&self, dir: Option<&Path>, args: &[&str], input: &Value) -> Result<Value, String> {
        use std::io::Write;
        let token = self.person.as_deref().ok_or("this console acts for no one: start it at a terminal (cpt-console gui) to act from it")?;
        let mut cmd = self.client(dir).command(args);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).env(CONSOLE_GRANT, token);
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(input.to_string().as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            serde_json::from_slice(&out.stdout).map_err(|e| format!("cpt's answer is not JSON: {e}"))
        } else {
            Err(error_of(&out.stderr))
        }
    }

    /// `cpt <args>` with `input` on its standard input, answering `schema` (not as the person).
    pub fn send(&self, args: &[&str], input: &Value, schema: &str) -> Result<Value, String> {
        self.client(None).send(args, input, schema).map(|a| a.value).map_err(|e| e.to_string())
    }

    /// `cpt <args>` as the person (with the grant), in the tree or `dir`: cpt's answer (JSON
    /// when it gave JSON, else its text), or its error.
    pub fn person_run(&self, dir: Option<&Path>, args: &[&str]) -> Result<Value, String> {
        let token = self.person.as_deref().ok_or("this console acts for no one: start it at a terminal (cpt-console gui) to act from it")?;
        let mut cmd = self.client(dir).command(args);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env(CONSOLE_GRANT, token);
        let out = cmd.output().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let v = serde_json::from_str::<Value>(&text)
            .or_else(|_| text.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()).ok_or(()))
            .unwrap_or_else(|_| Value::String(text.trim().to_owned()));
        if out.status.success() {
            Ok(v)
        } else {
            Err(error_of(&out.stderr))
        }
    }

    /// `cpt <args>` answering `schema`, also when it exits non-zero to say "not yet" (`cpt kit
    /// status` exits 1 while a kit is not all adopted): its JSON if it wrote one, else its error.
    pub fn json_status(&self, dir: Option<&Path>, args: &[&str], schema: &str) -> Result<Value, String> {
        let mut cmd = self.client(dir).command(args);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = cmd.output().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(v) if v.get("schema").is_none_or(|s| s == schema) && v.is_object() => Ok(v),
            _ => Err(error_of(&out.stderr)),
        }
    }

    /// `cpt <args>` that answers one JSON per line, each `schema`.
    pub fn lines(&self, args: &[&str], schema: &str) -> Result<Vec<Value>, String> {
        self.client(None).lines(args, schema, 8 << 20).and_then(|lines| lines.collect()).map_err(|e| e.message)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_refresh_asks_each_question_once_and_the_next_asks_again() {
        let asked = std::sync::atomic::AtomicU32::new(0);
        let ask = || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            Ok(Value::from(asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst)))
        };
        let one = Refresh::default();
        std::thread::scope(|t| {
            for _ in 0..4 {
                t.spawn(|| assert_eq!(one.read(None, &["hold", "list"], ask).unwrap(), 0));
            }
        });
        // Another question, or the same in another folder, is its own.
        assert_eq!(one.read(Some(Path::new("/a")), &["hold", "list"], ask).unwrap(), 1);
        assert_eq!(Refresh::default().read(None, &["hold", "list"], ask).unwrap(), 2);
    }
}
