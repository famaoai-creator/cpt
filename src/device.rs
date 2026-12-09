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

pub fn lock(state: &Path, device: &str, me: &CompartmentId) -> Result<fs::File, String> {
    let dir = state.join("device");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = dir.join(format!("{device}.lock"));
    let mut f = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&p).map_err(|e| e.to_string())?;
    match f.try_lock() {
        Ok(()) => {
            use std::io::{Seek, Write};
            let _ = f.set_len(0);
            let _ = f.rewind();
            let _ = write!(f, "{me}");
            Ok(f)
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
    let p = state.join("device").join(format!("{device}.lock"));
    let f = fs::OpenOptions::new().read(true).write(true).open(&p).ok()?;
    match f.try_lock() {
        Ok(()) => None,
        Err(_) => fs::read_to_string(&p).ok().filter(|s| !s.is_empty()),
    }
}

/// Read `text` aloud on the person's speaker for `me`.
pub fn speak(root: &Path, state: &Path, me: &CompartmentId, role: Option<&str>, text: &str, by: &str) -> Result<usize, String> {
    let row = |allowed: bool, why: Option<&str>| {
        json!({ "tool": "cpt device", "access": "device", "device": "speaker", "compartment": me, "allowed": allowed,
                "chars": text.chars().count(), "sha256": sha256_hex(text.as_bytes()), "by": by, "reason": why })
    };
    let r = (|| -> Result<usize, String> {
        may_use(root, me, role, "speaker")?;
        let n = text.chars().count();
        if text.trim().is_empty() || n > SPEAK_CHARS {
            return Err(format!("say 1 to {SPEAK_CHARS} characters"));
        }
        if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            return Err("the text has control characters".into());
        }
        let _held = lock(state, "speaker", me)?;
        let dir = crate::platform::fresh_private_dir("cpt-speak").map_err(|e| e.to_string())?;
        let file = dir.join("text.txt");
        let out = fs::write(&file, text).map_err(|e| e.to_string()).and_then(|_| {
            let backend = crate::seam::Config::load(crate::secrets::config_dir_from_env().as_deref())?.here("speaker")?;
            let argv = backend.plan(&crate::seam::Req::Speak { file: &file }, &file)?;
            let mut c = std::process::Command::new(&argv[0]);
            c.args(&argv[1..]);
            crate::runtime::output_within(c, Duration::from_secs(300))
        });
        let _ = fs::remove_dir_all(&dir);
        let o = out?;
        if !o.status.success() {
            return Err(format!("the speaker failed: {}", String::from_utf8_lossy(&o.stderr).trim()));
        }
        Ok(n)
    })();
    audit::append(root, &row(r.is_ok(), r.as_ref().err().map(String::as_str)))?;
    r
}
