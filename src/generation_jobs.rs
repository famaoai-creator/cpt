//! Private video receipts. Only a server operation ID and a digest of the
//! authorized request persist. Credentials and input files are never copied.
use crate::{audit, platform};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    Wait,
    Submit,
    Poll(String),
    Resume(String),
}

impl Action {
    pub fn parse(submit: bool, poll: Option<&str>, resume: Option<&str>) -> Result<Self, String> {
        match (submit, poll, resume) {
            (false, None, None) => Ok(Self::Wait),
            (true, None, None) => Ok(Self::Submit),
            (false, Some(id), None) => Ok(Self::Poll(id.into())),
            (false, None, Some(id)) => Ok(Self::Resume(id.into())),
            _ => Err("choose one of submit, poll or resume".into()),
        }
    }
    pub(crate) fn writes(&self) -> bool {
        matches!(self, Self::Wait | Self::Resume(_))
    }
    pub(crate) fn new_request(&self) -> bool {
        matches!(self, Self::Wait | Self::Submit)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Job {
    id: String,
    binding: String,
    engine: String,
    remote: String,
    status: String,
    progress: Option<u64>,
    created: i64,
}

fn directory(state: &Path, root: &Path) -> PathBuf {
    state.join("generation-jobs").join(audit::sha256_hex(root.as_os_str().as_encoded_bytes()))
}

fn checked_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
        return Err("invalid generation job ID".into());
    }
    Ok(dir.join(format!("{id}.json")))
}
fn read(path: &Path) -> Result<Job, String> {
    let meta = path.symlink_metadata().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "generation job not found in this tree. Check cpt generate jobs",
        _ => "cannot read generation job record",
    })?;
    if !meta.is_file() || meta.len() > 65536 {
        return Err("invalid generation job record".into());
    }
    let bytes = fs::read(path).map_err(|_| "cannot read generation job record")?;
    let job: Job = serde_json::from_slice(&bytes).map_err(|_| "invalid generation job record")?;
    if path.file_stem().and_then(|s| s.to_str()) != Some(&job.id)
        || checked_path(Path::new(""), &job.id).is_err()
        || job.progress.is_some_and(|p| p > 100)
        || !matches!(job.status.as_str(), "submitting" | "submitted" | "queued" | "in_progress" | "completed" | "delivered" | "failed" | "cancelled")
    {
        return Err("invalid generation job record".into());
    }
    Ok(job)
}
fn save(path: &Path, job: &Job) -> Result<(), String> {
    cpt_client::files::replace_private(path, &serde_json::to_vec(job).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
impl Job {
    fn receipt(&self) -> Value {
        let next_action = match self.status.as_str() {
            "submitting" => "check_provider",
            "submitted" | "queued" | "in_progress" => "poll",
            "completed" => "resume",
            _ => "none",
        };
        json!({"next_action":next_action,"schema":"cpt.generation-job/1","id":self.id,"engine":self.engine,"status":self.status,"progress":self.progress,
            "created":self.created,"remote_cancelled":false})
    }
    fn terminal(&self) -> bool {
        matches!(self.status.as_str(), "delivered" | "cancelled" | "failed")
    }
}

pub fn list(state: &Path, root: &Path) -> Result<Value, String> {
    let dir = directory(state, root);
    if !dir.try_exists().map_err(|e| e.to_string())? {
        return Ok(json!({"items":[],"unreadable":0}));
    }
    let mut items = Vec::new();
    let mut unreadable = 0usize;
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|e| e == "json") {
            match read(&path) {
                Ok(job) => items.push(job.receipt()),
                Err(_) => unreadable += 1,
            }
        }
    }
    items.sort_by_key(|v| std::cmp::Reverse(v["created"].as_i64()));
    Ok(json!({"items":items,"unreadable":unreadable}))
}

/// Stop local retrieval. No delete or cancel request is implied at the provider.
pub fn cancel(state: &Path, root: &Path, id: &str) -> Result<Value, String> {
    let path = checked_path(&directory(state, root), id)?;
    read(&path)?; // Do not create lock files for unknown IDs.
    let _lock = platform::lock_file(&path.with_extension("lock"))?;
    let mut job = read(&path)?;
    if job.terminal() {
        return Err(format!("job is already {}", job.status));
    }
    audit::append(root, &json!({"event":"generation-cancel","job":id,"engine":job.engine,"remote_cancelled":false}))?;
    job.status = "cancelled".into();
    save(&path, &job)?;
    Ok(job.receipt())
}

pub(crate) struct Handle {
    path: PathBuf,
    job: Job,
    // One polling process, independent of the brief cancellation/commit lock.
    _worker: platform::Locked,
}
impl Handle {
    pub fn open(state: &Path, root: &Path, action: &Action, engine: &str, binding: String) -> Result<Self, String> {
        let dir = directory(state, root);
        platform::create_private_dir(&dir).map_err(|e| e.to_string())?;
        let id = match action {
            Action::Submit => {
                let mut random = [0; 16];
                getrandom::getrandom(&mut random).map_err(|e| e.to_string())?;
                random.iter().map(|b| format!("{b:02x}")).collect()
            }
            Action::Poll(id) | Action::Resume(id) => id.clone(),
            Action::Wait => return Err("expected asynchronous job".into()),
        };
        let path = checked_path(&dir, &id)?;
        if *action != Action::Submit {
            read(&path)?;
        }
        let _worker = platform::try_lock_file(&path.with_extension("worker"))?.ok_or("another process is retrieving this job")?;
        let job = if *action == Action::Submit {
            let job = Job {
                id,
                binding,
                engine: engine.into(),
                remote: String::new(),
                status: "submitting".into(),
                progress: None,
                created: crate::clock::now_unix(),
            };
            save(&path, &job)?;
            job
        } else {
            let job = read(&path)?;
            if job.binding != binding || job.engine != engine || job.id != id {
                return Err("generation job does not match these inputs, scope, output or provider".into());
            }
            if job.terminal() {
                return Err(format!("job is already {}", job.status));
            }
            if job.remote.is_empty() {
                return Err("submission outcome unknown; no provider ID recorded, check provider before retrying".into());
            }
            job
        };
        Ok(Self { path, job, _worker })
    }
    pub fn failure(&self, reason: String) -> String {
        let latest = read(&self.path).ok();
        let job = latest.as_ref().unwrap_or(&self.job);
        if job.terminal() {
            format!("{reason}. Job {} is {}", job.id, job.status)
        } else if job.remote.is_empty() {
            format!("{reason}. Job {} has no confirmed provider ID. Check the provider before submitting again", job.id)
        } else {
            format!("{reason}. Check cpt generate jobs and use --poll {} with the original arguments to avoid another submission", job.id)
        }
    }
    pub fn remote(&self) -> &str {
        &self.job.remote
    }
    pub fn receipt(&self) -> Value {
        self.job.receipt()
    }
    pub fn active(&self) -> Result<(), String> {
        if read(&self.path)?.terminal() {
            return Err("generation job is no longer active".into());
        }
        Ok(())
    }
    pub fn record_submitted(&mut self, remote: &str) -> Result<(), String> {
        let _lock = platform::lock_file(&self.path.with_extension("lock"))?;
        let mut current = read(&self.path)?;
        if current.remote.is_empty() && !remote.is_empty() {
            current.remote = remote.into();
        }
        if current.terminal() {
            save(&self.path, &current)?;
            self.job = current;
            return Err("generation job is no longer active".into());
        }
        current.status = "submitted".into();
        save(&self.path, &current)?;
        self.job = current;
        Ok(())
    }
    pub fn update(&mut self, remote: &str, status: &str, progress: Option<u64>) -> Result<(), String> {
        let _lock = platform::lock_file(&self.path.with_extension("lock"))?;
        let current = read(&self.path)?;
        if current.terminal() {
            self.job = current;
            return Err("generation job is no longer active".into());
        }
        self.job.remote = remote.into();
        self.job.status = status.into();
        self.job.progress = progress;
        save(&self.path, &self.job)
    }
    pub fn finish(&mut self, deliver: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let _lock = platform::lock_file(&self.path.with_extension("lock"))?;
        let current = read(&self.path)?;
        if current.terminal() {
            self.job = current;
            return Err("generation job is no longer active".into());
        }
        deliver()?;
        self.job.status = "delivered".into();
        save(&self.path, &self.job)
    }
}
