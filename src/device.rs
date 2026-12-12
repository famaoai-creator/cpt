//! The person's devices lent to compartments' sessions: the personal compartment lends a
//! device (`[lend] speaker = ["company-b"]`), the compartment's label takes it
//! (`devices = ["speaker"]`), its session's role may narrow it. One user at a time;
//! each use is recorded (what was said: its length and hash, not its text).
use crate::audit::{self, sha256_hex};
use crate::intake::compartments;
use crate::label::CompartmentId;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// The longest text read aloud at once.
pub const SPEAK_CHARS: usize = 2000;

/// Whether `me` (as `role`) may use `device` now, and why not.
pub fn may_use(root: &Path, me: &CompartmentId, role: Option<&str>, device: &str) -> Result<(), crate::CptError> {
    if !crate::seam::name_ok(device) {
        return Err("invalid device name".into());
    }
    let all = compartments(root)?;
    let mine = all.iter().find(|c| &c.id == me).ok_or_else(|| crate::CptError::not_found(format!("'{me}' is not an active compartment")))?;
    if !mine.label.devices.iter().any(|d| d == device) {
        return Err(format!("'{me}' does not take the {device}: its label's devices does not name it").into());
    }
    if let Some(r) = role {
        if !mine.label.role(r)?.uses_device(device) {
            return Err(format!("the role '{r}' does not use the {device}").into());
        }
    }
    if mine.label.personal {
        return Ok(());
    }
    let lender: Vec<_> = all.iter().filter(|c| c.label.personal).collect();
    match lender.as_slice() {
        [p] if p.label.lend.get(device).is_some_and(|to| to.contains(me)) => Ok(()),
        [p] => Err(format!("the personal compartment '{}' does not lend the {device} to '{me}' ([lend] {device} = [...])", p.id).into()),
        [] => Err(format!("no personal compartment lends the {device}").into()),
        _ => Err("more than one compartment says personal = true".into()),
    }
}

/// A device held by one user, let go when this is dropped. The lock is taken off, not only
/// its file closed: a program this process is starting on another thread has a copy of the
/// open file until it execs, and the OS keeps a lock as long as any copy is open.
#[derive(Debug)]
pub struct Held(fs::File);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub fn lock(state: &Path, device: &str, me: &CompartmentId) -> Result<Held, String> {
    if !crate::seam::name_ok(device) {
        return Err("invalid device name".into());
    }
    let dir = state.join("device");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = dir.join(format!("{device}.lock"));
    let mut f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&p)
        .map_err(|e| format!("cannot open the lock {}: {e}", p.display()))?;
    match f.try_lock() {
        Ok(()) => {
            use std::io::{Seek, Write};
            let _ = f.set_len(0);
            let _ = f.rewind();
            let _ = write!(f, "{me}");
            Ok(Held(f))
        }
        Err(fs::TryLockError::WouldBlock) => {
            let who = fs::read_to_string(&p).unwrap_or_default();
            Err(format!("the {device} is in use ({}): try again when it is free", if who.is_empty() { "by another" } else { &who }))
        }
        Err(fs::TryLockError::Error(e)) => Err(format!("cannot lock the {device}: {e}")),
    }
}

/// Who has the device now, if anyone.
pub fn holder(state: &Path, device: &str) -> Option<String> {
    if !crate::seam::name_ok(device) {
        return None;
    }
    let p = state.join("device").join(format!("{device}.lock"));
    let f = fs::OpenOptions::new().read(true).write(true).open(&p).ok()?;
    match f.try_lock() {
        // Taken only to ask: taken off again, not left to the closing of the file (see `Held`).
        Ok(()) => {
            let _ = f.unlock();
            None
        }
        Err(_) => fs::read_to_string(&p).ok().filter(|s| !s.is_empty()),
    }
}

/// Read `text` aloud on the person's speaker for `me`.
pub fn speak(root: &Path, state: &Path, me: &CompartmentId, role: Option<&str>, text: &str, by: &str) -> Result<usize, String> {
    send_text(root, state, me, role, TextOutput { device: "speaker", text, by })
}

/// Send text to a custom output using the compartment's lending permissions.
pub fn output(root: &Path, state: &Path, me: &CompartmentId, role: Option<&str>, request: TextOutput<'_>) -> Result<usize, String> {
    if !crate::seam::name_ok(request.device) {
        return Err("invalid device name".into());
    }
    if request.device == "speaker" {
        return Err("use device_speak for the speaker".into());
    }
    send_text(root, state, me, role, request)
}

pub struct TextOutput<'a> {
    pub device: &'a str,
    pub text: &'a str,
    pub by: &'a str,
}

fn send_text(root: &Path, state: &Path, me: &CompartmentId, role: Option<&str>, request: TextOutput<'_>) -> Result<usize, String> {
    let TextOutput { device, text, by } = request;
    let n = text.chars().count();
    let r = (|| -> Result<usize, String> {
        may_use(root, me, role, device)?;
        if text.trim().is_empty() || n > SPEAK_CHARS {
            return Err(format!("send 1 to {SPEAK_CHARS} characters"));
        }
        if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            return Err("the text has control characters".into());
        }
        let _held = lock(state, device, me)?;
        may_use(root, me, role, device)?;
        let config_dir = cpt_client::env::config_dir();
        let config = if device == "speaker" {
            crate::seam::Config::load(config_dir.as_deref())?
        } else {
            let config = crate::seam::Config::load_accepted(config_dir.as_deref(), state)?;
            if !matches!(config.classes.get(device), Some(crate::seam::Class::Output {})) {
                return Err(format!("'{device}' is not a declared output"));
            }
            config
        };
        deliver(&config, device, text, Duration::from_secs(300)).map_err(|e| format!("{e}; run cpt device doctor {device} outside the session"))?;
        Ok(n)
    })();
    audit::append(
        root,
        &json!({
            "tool": "cpt device", "access": "device", "device": device, "compartment": me, "allowed": r.is_ok(),
            "chars": n, "sha256": sha256_hex(text.as_bytes()), "by": by, "reason": r.as_ref().err()
        }),
    )?;
    r
}

/// Run the output backend with a private text file. Device doctor uses this with a fixed sample.
pub fn deliver(config: &crate::seam::Config, device: &str, text: &str, timeout: Duration) -> Result<(), String> {
    if !config.outputs().any(|name| name == device) {
        return Err(format!("'{device}' is not an output"));
    }
    let backend = config.here(device)?;
    let dir = crate::platform::fresh_private_dir("cpt-output").map_err(|e| e.to_string())?;
    let result = (|| {
        let file = dir.join("text.txt");
        fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
        let argv = backend.plan(&crate::seam::Req::Speak { file: &file }, &file)?;
        let mut command = std::process::Command::new(&argv[0]);
        command.args(&argv[1..]);
        if device != "speaker" {
            if !Path::new(&argv[0]).is_absolute() {
                return Err(format!("the {device} backend '{}' needs an absolute program path", backend.id));
            }
            command.env_clear().current_dir(&dir);
        }
        let out = crate::runtime::output_within(command, timeout)?;
        if !out.status.success() {
            return Err(format!("the {device} backend '{}' failed ({})", backend.id, out.status));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}
