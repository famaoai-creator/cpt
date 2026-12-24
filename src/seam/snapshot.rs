//! File-backed device capture. Routing, event policy and publication stay with the caller.
use super::{Backend, Config};
use std::fs;

fn config() -> Result<Config, String> {
    Config::load(cpt_client::env::config_dir().as_deref())
}

/// What a device capture brought.
pub struct Capture {
    pub bytes: Vec<u8>,
    /// png, wav, jpg.
    pub ext: &'static str,
    pub window: Option<crate::platform::FrontWindow>,
}

/// The largest capture kept.
pub const CAPTURE_BYTES: u64 = 64 << 20;

/// Capture with this system's own tools (the device seam's backends, [`crate::seam`]).
pub fn capture_here(device: &str, input: Option<&str>, seconds: u32) -> Result<Capture, String> {
    let seams = config()?;
    let ext = seams.capture_ext(device).ok_or_else(|| format!("cpt does not capture '{device}'"))?;
    capture_checked(&seams.here(device)?, ext, input, seconds, None, false, &|| Ok(()))?.ok_or_else(|| "capture did not match its window".into())
}

pub(crate) fn capture_front_window(
    app: &str,
    title: &str,
    timeout: std::time::Duration,
    check: &dyn Fn() -> Result<(), String>,
) -> Result<Option<Capture>, String> {
    capture_checked(&config()?.here("window")?, "png", None, 1, Some((app, title, timeout)), false, check)
}

pub(crate) fn confirm_front_window(app: &str, title: &str, timeout: std::time::Duration, check: &dyn Fn() -> Result<(), String>) -> Result<bool, String> {
    Ok(capture_checked(&config()?.here("window")?, "png", None, 1, Some((app, title, timeout)), true, check)?.is_some())
}

/// A window of `app` whose title holds `title`, in front or not, through the `app-window`
/// seam (`devices.toml`): its PNG and the window the backend says it took. None when the
/// backend took another app's window, or one whose title does not hold `title`.
pub(crate) fn capture_app_window(
    app: &str,
    title: &str,
    timeout: std::time::Duration,
    check: &dyn Fn() -> Result<(), String>,
) -> Result<Option<Capture>, String> {
    app_picture(&config()?.here("app-window")?, app, title, timeout, check)
}

pub(super) fn app_picture(
    backend: &Backend,
    app: &str,
    title: &str,
    timeout: std::time::Duration,
    check: &dyn Fn() -> Result<(), String>,
) -> Result<Option<Capture>, String> {
    capture_checked(backend, "png", None, 1, Some((app, title, timeout)), false, check)
}

fn capture_checked(
    backend: &Backend,
    ext: &'static str,
    input: Option<&str>,
    seconds: u32,
    expected: Option<(&str, &str, std::time::Duration)>,
    probe_only: bool,
    check: &dyn Fn() -> Result<(), String>,
) -> Result<Option<Capture>, String> {
    use crate::platform::{parse_front_window, Os, Shot};
    use crate::seam::Req;
    use std::process::Command;
    use std::time::Duration;
    let deadline = expected.map(|(_, _, timeout)| std::time::Instant::now() + timeout);
    let run = |argv: &[String], secs: u64| -> Result<String, String> {
        let mut c = Command::new(cpt_client::platform::program_on_path(&argv[0])?);
        c.args(&argv[1..]);
        let timeout = deadline.map_or(Duration::from_secs(secs), |end| end.saturating_duration_since(std::time::Instant::now()));
        if timeout.is_zero() {
            return Err("app window capture timed out".into());
        }
        let o = crate::runtime::output_while(c, timeout, std::process::Stdio::null(), check)?;
        if !o.status.success() {
            return Err(format!("{} failed: {}", argv[0], String::from_utf8_lossy(&o.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let device = backend.device.as_str();
    let dir = crate::platform::fresh_private_dir("cpt-capture").map_err(|e| e.to_string())?;

    let mut window = None;
    let r = (|| -> Result<Option<Vec<u8>>, String> {
        let out = dir.canonicalize().map_err(cpt_client::files::failed("resolve", &dir))?.join(format!("c.{ext}"));
        let argv = match device {
            "app-window" => {
                let (app, title, _) = expected.ok_or("app-window capture requires an app")?;
                backend.plan(&Req::ShotOf { app, title }, &out)?
            }
            "screen" => backend.plan(&Req::Shot(&Shot::Screen), &out)?,
            "window" => {
                let w = parse_front_window(Os::host(), &run(&backend.plan(&Req::Probe, &out)?, 30)?)?;
                if expected.is_some_and(|(app, title, _)| w.app != app || w.title != title) {
                    return Ok(None);
                }
                window = Some(w.clone());
                if probe_only {
                    return Ok(Some(Vec::new()));
                }
                backend.plan(&Req::Shot(&Shot::Window(w)), &out)?
            }
            _ => backend.plan(&Req::Record { input, seconds }, &out)?,
        };
        let report = run(&argv, u64::from(seconds) + 30)?;
        if device == "app-window" {
            let (app, title, _) = expected.ok_or("app-window capture requires an app")?;
            let took = parse_front_window(Os::host(), &report)?;
            if took.app != app || !took.title.contains(title) {
                return Ok(None);
            }
            window = Some(took);
        } else if let Some(before) = &window {
            // A changed front window may expose a different compartment.
            let after = parse_front_window(Os::host(), &run(&backend.plan(&Req::Probe, &out)?, 30)?)?;
            if after != *before {
                return Err("the window in front changed during the capture: nothing kept (capture again)".into());
            }
        }
        let m = fs::symlink_metadata(&out)
            .map_err(|_| format!("the {device} backend '{}' wrote no file (a person may have to allow it: cpt device doctor)", backend.id))?;
        if !m.is_file() || m.len() > CAPTURE_BYTES {
            return Err("the capture is not a plain file of at most 64 MiB".into());
        }
        let file = crate::platform::open_in_place(&out).map_err(cpt_client::files::failed("open", &out))?;
        let meta = file.metadata().map_err(cpt_client::files::failed("read", &out))?;
        if !meta.is_file() || crate::platform::file_id(&m) != crate::platform::file_id(&meta) {
            return Err("the capture file changed before it could be read".into());
        }
        let bytes = cpt_client::files::read_at_most(file, CAPTURE_BYTES).map_err(|e| match cpt_client::files::too_large(&e) {
            Some(_) => "the capture file changed size".to_owned(),
            None => e.to_string(),
        })?;
        if bytes.len() as u64 != m.len() {
            return Err("the capture file changed size".into());
        }
        if ext == "wav" {
            if bytes.len() <= 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
                return Err(format!("the {device} backend '{}' did not write a wav file", backend.id));
            }
        } else {
            // Scheduled app windows are decoded by the fingerprint step; window video is validated by the encoder and frame-count check.
            super::visual::validate_image(&bytes, ext, device != "app-window").map_err(|e| format!("the {device} backend '{}': {e}", backend.id))?;
        }
        Ok(Some(bytes))
    })();
    let _ = fs::remove_dir_all(&dir);
    Ok(r?.map(|bytes| Capture { bytes, ext, window }))
}
