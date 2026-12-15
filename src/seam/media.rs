//! Host boundary for device capture. Devices propose commands and decode inventories.
use crate::adapter::wasm::WasmDriver;
pub use cpt_adapter::driver::media::Input;
use cpt_adapter::driver::media::{approved, diagnose, Diagnosis, CAMERAS, CAMERA_VIDEO, CAPTURE, ENCODE_VIDEO, FRAME, INVENTORY, KEEP_AWAKE, STDERR_BYTES};
use cpt_adapter::driver::{Driver, Host, Job};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The longest a media program's thread is waited for once the program is done: each of the
/// video encoder's two threads at its finish (the writer of its input, the reader of its
/// output).
pub(crate) const THREAD_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub driver: PathBuf,
    pub sha256: String,
}

pub struct CaptureDevices {
    pub(super) driver: Box<dyn Driver>,
    /// The approved profile's driver: every plan must be its plan.
    pub(super) reference: Box<dyn Driver>,
    pub(super) host: Host,
    /// The programs the plans run, by the tool a step names (the person's settings).
    pub(super) programs: BTreeMap<String, PathBuf>,
}

/// The programs the capture-audio settings give for this system's approved profile: each
/// set under its tool's name (an absolute path), the one the inventory runs required.
pub fn programs(settings: &serde_json::Value) -> Result<BTreeMap<String, PathBuf>, String> {
    let os = crate::platform::Os::host().name();
    let reference = approved(os).ok_or("no approved capture device command profile for this OS")?;
    let programs = registered_programs(settings);
    let job = Job { verb: INVENTORY.into(), host: Host { os: os.into(), ..Host::default() }, ..Job::default() };
    let needed = reference.plan(&job)?.steps.first().map(|s| s.tool.clone()).unwrap_or_default();
    if !programs.get(&needed).is_some_and(|p| p.is_absolute() && p.is_file()) {
        return Err(format!("capture settings need an absolute path of {needed} (\"{needed}\" = ...)"));
    }
    Ok(programs)
}

/// Collect paths without requiring the inventory tool. The approved command
/// plan checks its own executable immediately before use.
pub(crate) fn registered_programs(settings: &serde_json::Value) -> BTreeMap<String, PathBuf> {
    program_settings().into_iter().filter_map(|tool| settings.get(&tool)?.as_str().map(|path| (tool, PathBuf::from(path)))).collect()
}

/// The names of the settings [`programs`] reads (for the settings' own check).
pub fn program_settings() -> Vec<String> {
    approved(crate::platform::Os::host().name()).map(|r| r.describe().tools).unwrap_or_default()
}

impl CaptureDevices {
    pub fn here(config: &Path, definition: Option<&Definition>, programs: &BTreeMap<String, PathBuf>, camera: bool) -> Result<Self, crate::CptError> {
        Self::for_profile(config, definition, programs, if camera { &[CAMERAS, FRAME] } else { &[INVENTORY, CAPTURE] })
    }

    pub(crate) fn video(config: &Path, definition: Option<&Definition>, programs: &BTreeMap<String, PathBuf>, camera: bool) -> Result<Self, crate::CptError> {
        Self::for_profile(config, definition, programs, if camera { &[CAMERAS, CAMERA_VIDEO, ENCODE_VIDEO] } else { &[ENCODE_VIDEO] })
    }

    fn for_profile(config: &Path, definition: Option<&Definition>, programs: &BTreeMap<String, PathBuf>, required: &[&str]) -> Result<Self, crate::CptError> {
        let os = crate::platform::Os::host().name();
        let Some(reference) = approved(os) else {
            return Err("no approved capture device command profile for this OS".into());
        };
        let driver: Box<dyn Driver> = if let Some(definition) = definition {
            if definition.driver.as_os_str().is_empty() || !definition.driver.components().all(|part| matches!(part, Component::Normal(_))) {
                return Err("device driver must be a relative path beneath the CPT config directory".into());
            }
            let directory = config.canonicalize().map_err(|e| format!("{}: {e}", config.display()))?;
            let requested = directory.join(&definition.driver);
            if requested.canonicalize().map_err(|e| format!("{}: {e}", requested.display()))? != requested {
                return Err(crate::CptError::refused("device driver may not traverse links"));
            }
            Box::new(WasmDriver::load(&requested, &definition.sha256)?)
        } else {
            approved(os).ok_or("no approved capture device command profile for this OS")?
        };
        let describe = driver.describe();
        let tools = reference.describe().tools;
        if !describe.platforms.iter().any(|platform| platform == os)
            || !required.iter().all(|verb| describe.verbs.iter().any(|v| v == *verb))
            || describe.tools.is_empty()
            || !tools.starts_with(&describe.tools)
        {
            return Err("device driver does not implement the requested capture media profile".into());
        }
        let host = Host { os: os.into(), ..Host::default() };
        Ok(Self { driver, reference, host, programs: programs.clone() })
    }

    pub(super) fn job(&self, verb: &str) -> Job {
        Job { verb: verb.into(), host: self.host.clone(), ..Job::default() }
    }

    /// The command of `job`'s plan, run with the program the settings give for its tool.
    pub(super) fn command(&self, job: &Job) -> Result<Command, String> {
        self.command_using(job, None)
    }

    fn command_using(&self, job: &Job, program: Option<&Path>) -> Result<Command, String> {
        let plan = self.driver.plan(job)?;
        // The host approves the exact bounded recipe of the approved profile. A generic
        // allowlist of the tool would also permit protocols, devices, filters and file writes.
        if plan != self.reference.plan(job)? {
            return Err("media driver proposed an unauthorized command plan".into());
        }
        let step = plan.steps.first().ok_or("the media plan has no step")?;
        let executable = match program {
            Some(p) => p,
            None => self
                .programs
                .get(&step.tool)
                .map(PathBuf::as_path)
                .filter(|p| p.is_absolute() && p.is_file())
                .ok_or_else(|| format!("this requires an absolute {} executable (\"{}\" = ... in the media settings)", step.tool, step.tool))?,
        };
        let args: Vec<_> = step.args.iter().map(String::as_str).collect();
        Ok(media_command(executable, &args))
    }

    pub fn devices(&self, camera: bool) -> Result<Vec<Input>, String> {
        let job = self.job(if camera { CAMERAS } else { INVENTORY });
        let bytes = collect(self.command(&job)?, true, 128 * 1024, Duration::from_secs(5), || Ok(()))?;
        let raw = String::from_utf8_lossy(&bytes);
        let decoded = self.driver.read(&job, &raw)?;
        let inputs: Vec<Input> = serde_json::from_str(&decoded).map_err(|e| e.to_string())?;
        if inputs.is_empty() || inputs.len() > 256 {
            return Err("device driver must report 1–256 inputs".into());
        }
        // Keep the full inventory so a driver cannot hide an ambiguous label or
        // attach a granted UID to a different native device index.
        let inventory = self.reference.read(&job, &raw)?;
        let verified: Vec<Input> = serde_json::from_str(&inventory).map_err(|e| e.to_string())?;
        let mut used = std::collections::BTreeSet::new();
        if inputs.len() != verified.len()
            || inputs.iter().any(|input| {
                !used.insert(input.index)
                    || !verified.iter().any(|actual| input.index == actual.index && input.uid == actual.uid && input.label == actual.label)
            })
        {
            return Err("device driver returned an unverified native input".into());
        }
        Ok(inputs)
    }

    /// Keep the machine awake while this process captures: the driver's keep-awake plan, run
    /// with `program` (the person's `keep_awake` setting), bound to this process. None when
    /// the driver declares none. It ends when the returned guard is dropped.
    pub fn keep_awake(&self, program: &Path) -> Result<Option<Awake>, String> {
        if !self.driver.describe().verbs.iter().any(|verb| verb == KEEP_AWAKE) {
            return Ok(None);
        }
        if !program.is_absolute() || !program.is_file() {
            return Err("keep_awake must be the absolute path of an executable".into());
        }
        let mut job = self.job(KEEP_AWAKE);
        job.options.insert("pid".into(), std::process::id().to_string());
        let child = self
            .command_using(&job, Some(program))?
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not keep the machine awake: {e}"))?;
        Ok(Some(Awake(child)))
    }
}

/// The system name (uid) of `input` for the drivers that open inputs by name.
pub(super) fn named(job: &mut Job, field: &str, input: &Input) {
    if let Some(uid) = &input.uid {
        job.options.insert(format!("{field}_uid"), uid.clone());
    }
}

fn media_command(executable: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(executable);
    command.args(args).env_clear().stdin(Stdio::null());
    for key in ["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
}

/// The guard of a keep-awake program: dropping it ends the program.
pub struct Awake(std::process::Child);

impl Awake {
    pub fn id(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn collect(
    command: Command,
    listing: bool,
    max: usize,
    timeout: Duration,
    authorize: impl FnMut() -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    collect_until(command, listing, max, timeout, authorize, || Ok(false))
}

/// How often a capture loop looks at `finish` (the stop) and `authorize`.
pub(super) const RECHECK: Duration = Duration::from_millis(100);

/// Whether a capture program that ended (or closed its output) did so because of a stop.
/// It is in cpt's group and dies of the same signal that sets the stop, on its own schedule:
/// cpt can find it gone before the flag is set. So `finish` is looked at again for up to
/// [`RECHECK`] (the settle) before the end counts as the program's own. A real device failure
/// is reported that much later; a stop that comes later still is lost, as before.
pub(super) fn ended_by_stop(finish: &mut impl FnMut() -> Result<bool, String>) -> Result<bool, String> {
    let until = Instant::now() + RECHECK;
    loop {
        if finish()? {
            return Ok(true);
        }
        if Instant::now() >= until {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a reader thread sent: at once with `until` None, else by then.
fn received<T>(from: &mpsc::Receiver<T>, until: Option<Instant>) -> Result<T, mpsc::RecvTimeoutError> {
    match until {
        Some(until) => from.recv_timeout(until.saturating_duration_since(Instant::now())),
        None => from.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
    }
}

pub(super) fn collect_until(
    mut command: Command,
    listing: bool,
    max: usize,
    timeout: Duration,
    mut authorize: impl FnMut() -> Result<(), String>,
    mut finish: impl FnMut() -> Result<bool, String>,
) -> Result<Vec<u8>, String> {
    authorize()?;
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("could not start media backend: {e}"))?;
    // A listing is on stderr (AVFoundation, DirectShow) or on stdout (`ffmpeg -sources`):
    // it is read from both, stderr first, each as long as a listing may be.
    let listed = listing.then(|| {
        let stdout = child.stdout.take().expect("the media program's stdout is piped");
        std::thread::spawn(move || cpt_client::files::read_at_most(stdout, max as u64))
    });
    let stream: Box<dyn Read + Send> = if listing {
        Box::new(child.stderr.take().expect("the media program's stderr is piped"))
    } else {
        Box::new(child.stdout.take().expect("the media program's stdout is piped"))
    };
    // The readers send what they read, so that a wait for them can be bounded.
    let diagnostics = child.stderr.take().map(|mut stderr| {
        let (send, diagnostics) = mpsc::channel();
        std::thread::spawn(move || {
            let read = (|| {
                let mut bounded = Vec::new();
                (&mut stderr).take(STDERR_BYTES as u64).read_to_end(&mut bounded)?;
                std::io::copy(&mut stderr, &mut std::io::sink())?;
                Ok::<_, std::io::Error>(bounded)
            })();
            let _ = send.send(read);
        });
        diagnostics
    });
    let (send, reader) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(cpt_client::files::read_at_most(stream, max as u64));
    });
    let deadline = Instant::now() + timeout;
    let mut recheck = Instant::now();
    // Ok(None): closed early by `finish`; what was read until then is the result.
    let status = loop {
        let now = Instant::now();
        if now >= recheck {
            match finish() {
                Ok(true) => break Ok(None),
                Ok(false) => {}
                Err(error) => break Err(error),
            }
            if let Err(error) = authorize() {
                break Err(error);
            }
            recheck = now + RECHECK;
        }
        match child.try_wait() {
            Ok(Some(status)) if listing || status.success() => break Ok(Some(status)),
            Ok(Some(status)) => match ended_by_stop(&mut finish) {
                Ok(true) => break Ok(None),
                Ok(false) => break Ok(Some(status)),
                Err(error) => break Err(error),
            },
            Ok(None) if Instant::now() < deadline => {}
            Ok(None) => break Err("media backend exceeded its time limit".to_owned()),
            Err(error) => break Err(error.to_string()),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if !matches!(status, Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
    }
    let status = status?;
    // After a stop the program is gone (killed, or ended with the stop), but a child it left
    // may still hold its output: both readers are waited for THREAD_WAIT at most, together.
    // Past it nothing is kept: the read is not whole, and a stop must not wait out the segment.
    let until = status.is_none().then(|| Instant::now() + THREAD_WAIT);
    let over = |e: std::io::Error| match cpt_client::files::too_large(&e) {
        Some(_) => "device backend exceeded the allowed sample size".to_owned(),
        None => e.to_string(),
    };
    let mut bytes = match received(&reader, until) {
        Ok(read) => read.map_err(over)?,
        Err(mpsc::RecvTimeoutError::Timeout) => return Err(format!(
            "the capture program's output did not end within {} ms of the stop, so the segment is not kept: the capture-audio device driver's command leaves a child holding it. Make the command run the capture program itself (exec), not under a wrapper that outlives it",
            THREAD_WAIT.as_millis()
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => return Err("media reader stopped".into()),
    };
    let stdout = listed.map(|listed| listed.join().map_err(|_| "media reader stopped")?.map_err(over)).transpose()?;
    let diagnostics = diagnostics.and_then(|diagnostics| received(&diagnostics, until).ok().and_then(Result::ok));
    bytes.extend(stdout.unwrap_or_default());
    if !listing && status.is_some_and(|status| !status.success()) {
        return Err(device_failure(diagnostics.as_deref().unwrap_or_default()).into());
    }
    Ok(bytes)
}

/// The message shown to the person for a failed capture; the media driver reads why from
/// the tool's standard error (`driver::media::diagnose`). None of that output is shown.
pub(super) fn device_failure(diagnostics: &[u8]) -> &'static str {
    match diagnose(diagnostics) {
        Diagnosis::FrameRate => "camera does not support the configured frame rate",
        Diagnosis::Refused => "the operating system refused device access",
        Diagnosis::Busy => "the selected device is busy",
        Diagnosis::Unknown => "device backend could not open the input or return a valid sample",
    }
}
