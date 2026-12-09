//! Host boundary for meeting audio. Devices propose commands and decode inventories.
use crate::adapter::wasm::WasmDriver;
pub use cpt_adapter::driver::meeting_audio::Input;
use cpt_adapter::driver::meeting_audio::{
    approved, CAMERAS, CAPTURE, FRAME, INVENTORY, KEEP_AWAKE, SEGMENTS_300, SEGMENT_SECONDS_LEGACY,
    SEGMENT_SECONDS_MAX,
};
use std::collections::BTreeMap;
#[cfg(unix)]
use cpt_adapter::driver::meeting_audio::{CAPTURE_MONO, PLAY};
use cpt_adapter::driver::{Driver, Host, Job};
use serde::Deserialize;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub driver: PathBuf,
    pub sha256: String,
}

pub struct MeetingDevices {
    driver: Box<dyn Driver>,
    /// The approved profile's driver: every plan must be its plan.
    reference: Box<dyn Driver>,
    host: Host,
    /// The programs the plans run, by the tool a step names (the person's settings).
    programs: BTreeMap<String, PathBuf>,
}

/// The programs the meeting-audio settings give for this system's approved profile: each
/// set under its tool's name (an absolute path), the one the inventory runs required.
pub fn programs(settings: &serde_json::Value) -> Result<BTreeMap<String, PathBuf>, String> {
    let os = crate::platform::Os::host().name();
    let reference = approved(os).ok_or("no approved meeting device command profile for this OS")?;
    let tools = reference.describe().tools;
    let programs: BTreeMap<String, PathBuf> =
        tools.iter().filter_map(|t| settings.get(t).and_then(|v| v.as_str()).map(|p| (t.clone(), PathBuf::from(p)))).collect();
    let job = Job { verb: INVENTORY.into(), host: Host { os: os.into(), ..Host::default() }, ..Job::default() };
    let needed = reference.plan(&job)?.steps.first().map(|s| s.tool.clone()).unwrap_or_default();
    if !programs.get(&needed).is_some_and(|p| p.is_absolute() && p.is_file()) {
        return Err(format!("meeting audio settings need an absolute path of {needed} (\"{needed}\" = ...)"));
    }
    Ok(programs)
}

/// The names of the settings [`programs`] reads (for the settings' own check).
pub fn program_settings() -> Vec<String> {
    approved(crate::platform::Os::host().name()).map(|r| r.describe().tools).unwrap_or_default()
}

impl MeetingDevices {
    pub fn here(
        config: &Path,
        definition: Option<&Definition>,
        programs: &BTreeMap<String, PathBuf>,
        camera: bool,
    ) -> Result<Self, crate::CptError> {
        let os = crate::platform::Os::host().name();
        let Some(reference) = approved(os) else {
            return Err("no approved meeting device command profile for this OS".into());
        };
        let driver: Box<dyn Driver> = if let Some(definition) = definition {
            if definition.driver.as_os_str().is_empty()
                || !definition
                    .driver
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
            {
                return Err(
                    "device driver must be a relative path beneath the CPT config directory".into(),
                );
            }
            let directory = config.canonicalize().map_err(|e| e.to_string())?;
            let requested = directory.join(&definition.driver);
            if requested.canonicalize().map_err(|e| e.to_string())? != requested {
                return Err(crate::CptError::refused("device driver may not traverse links"));
            }
            Box::new(WasmDriver::load(&requested, &definition.sha256)?)
        } else {
            approved(os).ok_or("no approved meeting device command profile for this OS")?
        };
        let describe = driver.describe();
        let tools = reference.describe().tools;
        if !describe.platforms.iter().any(|platform| platform == os)
            || !(if camera {
                [CAMERAS, FRAME]
            } else {
                [INVENTORY, CAPTURE]
            })
            .into_iter()
            .all(|verb| describe.verbs.iter().any(|v| v == verb))
            || describe.tools.is_empty()
            || !tools.starts_with(&describe.tools)
        {
            return Err(
                "device driver does not implement the requested meeting media profile".into(),
            );
        }
        let host = Host {
            os: os.into(),
            ..Host::default()
        };
        Ok(Self {
            driver,
            reference,
            host,
            programs: programs.clone(),
        })
    }

    fn job(&self, verb: &str) -> Job {
        Job {
            verb: verb.into(),
            host: self.host.clone(),
            ..Job::default()
        }
    }

    /// The command of `job`'s plan, run with the program the settings give for its tool.
    fn command(&self, job: &Job) -> Result<Command, String> {
        self.command_using(job, None)
    }

    fn command_using(&self, job: &Job, program: Option<&Path>) -> Result<Command, String> {
        let plan = self.driver.plan(job)?;
        // The host approves the exact bounded recipe of the approved profile. A generic
        // allowlist of the tool would also permit protocols, devices, filters and file writes.
        if plan != self.reference.plan(job)? {
            return Err("meeting-audio driver proposed an unauthorized command plan".into());
        }
        let step = plan.steps.first().ok_or("the meeting-audio plan has no step")?;
        let executable = match program {
            Some(p) => p,
            None => self
                .programs
                .get(&step.tool)
                .map(PathBuf::as_path)
                .filter(|p| p.is_absolute() && p.is_file())
                .ok_or_else(|| format!("this requires an absolute {} executable (\"{}\" = ... in the meeting-audio settings)", step.tool, step.tool))?,
        };
        let args: Vec<_> = step.args.iter().map(String::as_str).collect();
        Ok(media_command(executable, &args))
    }

    pub fn devices(&self, camera: bool) -> Result<Vec<Input>, String> {
        let job = self.job(if camera { CAMERAS } else { INVENTORY });
        let bytes = collect(
            self.command(&job)?,
            true,
            128 * 1024,
            Duration::from_secs(5),
            || Ok(()),
        )?;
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
                    || !verified.iter().any(|actual| {
                        input.index == actual.index
                            && input.uid == actual.uid
                            && input.label == actual.label
                    })
            })
        {
            return Err("device driver returned an unverified native input".into());
        }
        Ok(inputs)
    }

    /// The longest segment this driver plans at once: 300 s when it declares so, else the
    /// 60 s every earlier driver plans.
    pub fn segment_limit(&self) -> u32 {
        if self.driver.describe().verbs.iter().any(|verb| verb == SEGMENTS_300) {
            SEGMENT_SECONDS_MAX
        } else {
            SEGMENT_SECONDS_LEGACY
        }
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

    /// Capture both tracks for `seconds` (stereo PCM: left microphone, right loopback).
    /// `authorize` revokes: the capture fails and keeps nothing. `finish` closes it early:
    /// what was captured until then is returned (shorter than planned).
    #[allow(clippy::too_many_arguments)]
    pub fn capture(
        &self,
        microphone: &Input,
        loopback: &Input,
        seconds: u32,
        max: usize,
        timeout: Duration,
        mut authorize: impl FnMut() -> Result<(), String>,
        finish: impl FnMut() -> Result<bool, String>,
    ) -> Result<Vec<u8>, String> {
        authorize()?;
        if seconds > self.segment_limit() {
            return Err(format!("the meeting-audio device driver captures at most {} s at once (it does not declare {SEGMENTS_300}): rebuild it from this cpt, or set segment_seconds to {} or less", self.segment_limit(), self.segment_limit()));
        }
        #[cfg(unix)]
        if self.can_stream_mono() {
            let inputs = self
                .split_commands(microphone, loopback, seconds)?
                .into_iter()
                .map(CapturePipe::start)
                .collect::<Result<Vec<_>, _>>()?;
            let mut pcm = Vec::new();
            forward_pcm(inputs, &mut pcm, timeout, max, 4, authorize, finish)?;
            return Ok(pcm);
        }
        collect_until(
            self.capture_command(microphone, loopback, seconds)?,
            false,
            max,
            timeout,
            authorize,
            finish,
        )
    }

    fn capture_command(
        &self,
        microphone: &Input,
        loopback: &Input,
        seconds: u32,
    ) -> Result<Command, String> {
        if microphone.index == loopback.index {
            return Err("microphone and loopback must be different inputs".into());
        }
        let mut job = self.job(CAPTURE);
        job.options.extend([
            ("microphone".into(), microphone.index.to_string()),
            ("loopback".into(), loopback.index.to_string()),
            ("seconds".into(), seconds.to_string()),
        ]);
        self.command(&job)
    }

    pub fn frame(
        &self,
        camera: &Input,
        fps: Option<u32>,
        timeout: Duration,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        let mut job = self.job(FRAME);
        job.options
            .insert("camera".into(), camera.index.to_string());
        if let Some(fps) = fps {
            job.options.insert("camera_fps".into(), fps.to_string());
        }
        let bytes = collect(
            self.command(&job)?,
            false,
            16 * 1024 * 1024,
            timeout,
            authorize,
        )?;
        if !bytes.starts_with(&[0xff, 0xd8, 0xff]) || !bytes.ends_with(&[0xff, 0xd9]) {
            return Err("camera backend returned an incomplete JPEG".into());
        }
        Ok(bytes)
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

fn collect(
    command: Command,
    listing: bool,
    max: usize,
    timeout: Duration,
    authorize: impl FnMut() -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    collect_until(command, listing, max, timeout, authorize, || Ok(false))
}

fn collect_until(
    mut command: Command,
    listing: bool,
    max: usize,
    timeout: Duration,
    mut authorize: impl FnMut() -> Result<(), String>,
    mut finish: impl FnMut() -> Result<bool, String>,
) -> Result<Vec<u8>, String> {
    authorize()?;
    let mut child = command
        .stdout(if listing {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start audio backend: {e}"))?;
    let stream: Box<dyn Read + Send> = if listing {
        Box::new(child.stderr.take().expect("the media program's stderr is piped"))
    } else {
        Box::new(child.stdout.take().expect("the media program's stdout is piped"))
    };
    let diagnostics = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut bounded = Vec::new();
            (&mut stderr).take(16 * 1024).read_to_end(&mut bounded)?;
            std::io::copy(&mut stderr, &mut std::io::sink())?;
            Ok::<_, std::io::Error>(bounded)
        })
    });
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stream
            .take((max + 1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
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
            recheck = now + Duration::from_millis(100);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(Some(status)),
            Ok(None) if Instant::now() < deadline => {}
            Ok(None) => break Err("audio backend exceeded its time limit".to_owned()),
            Err(error) => break Err(error.to_string()),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if !matches!(status, Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
    }
    let status = status?;
    let bytes = reader
        .join()
        .map_err(|_| "audio reader stopped")?
        .map_err(|e| e.to_string())?;
    let diagnostics = diagnostics.and_then(|reader| reader.join().ok().and_then(Result::ok));
    if bytes.len() > max {
        return Err("device backend exceeded the allowed sample size".into());
    }
    if !listing && status.is_some_and(|status| !status.success()) {
        let message = diagnostics
            .as_deref()
            .map(String::from_utf8_lossy)
            .unwrap_or_default();
        return Err(device_failure(&message).into());
    }
    Ok(bytes)
}

fn device_failure(diagnostics: &str) -> &'static str {
    let message = diagnostics.to_ascii_lowercase();
    if message.contains("selected framerate") && message.contains("not supported") {
        "camera does not support the configured frame rate"
    } else if [
        "permission denied",
        "not authorized",
        "access denied",
        "operation not permitted",
    ]
    .iter()
    .any(|reason| message.contains(reason))
    {
        "the operating system refused device access"
    } else if message.contains("device or resource busy") || message.contains("in use") {
        "the selected device is busy"
    } else {
        "device backend could not open the input or return a valid sample"
    }
}

impl MeetingDevices {
    #[cfg(unix)]
    pub fn stream(
        &self,
        microphone: &Input,
        loopback: &Input,
        seconds: u32,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<usize, String> {
        if self.can_stream_mono() {
            return Self::stream_commands(
                self.split_commands(microphone, loopback, seconds)?,
                seconds,
                4,
                authorize,
            );
        }
        Self::stream_command(
            self.capture_command(microphone, loopback, seconds)?,
            seconds,
            4,
            authorize,
        )
    }

    #[cfg(unix)]
    pub fn stream_mono(
        &self,
        input: &Input,
        seconds: u32,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<usize, String> {
        if !self.can_stream_mono() {
            return Err("the device driver does not declare mono capture".into());
        }
        Self::stream_command(self.mono_command(input, seconds)?, seconds, 2, authorize)
    }

    #[cfg(unix)]
    fn can_stream_mono(&self) -> bool {
        self.driver
            .describe()
            .verbs
            .iter()
            .any(|verb| verb == CAPTURE_MONO)
    }

    #[cfg(unix)]
    fn mono_command(&self, input: &Input, seconds: u32) -> Result<Command, String> {
        let mut job = self.job(CAPTURE_MONO);
        job.options.extend([
            ("input".into(), input.index.to_string()),
            ("seconds".into(), seconds.to_string()),
        ]);
        self.command(&job)
    }

    #[cfg(unix)]
    fn split_commands(
        &self,
        microphone: &Input,
        loopback: &Input,
        seconds: u32,
    ) -> Result<Vec<Command>, String> {
        if microphone.index == loopback.index {
            return Err("microphone and loopback must be different inputs".into());
        }
        Ok(vec![
            self.mono_command(microphone, seconds)?,
            self.mono_command(loopback, seconds)?,
        ])
    }

    #[cfg(unix)]
    fn stream_command(
        command: Command,
        seconds: u32,
        sample_bytes: usize,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<usize, String> {
        Self::stream_commands(vec![command], seconds, sample_bytes, authorize)
    }

    #[cfg(unix)]
    fn stream_commands(
        commands: Vec<Command>,
        seconds: u32,
        sample_bytes: usize,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<usize, String> {
        use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
        use std::io::IsTerminal;
        let output = std::io::stdout().lock();
        if output.is_terminal() {
            return Err("PCM stream requires redirected stdout".into());
        }
        let inputs = commands
            .into_iter()
            .map(CapturePipe::start)
            .collect::<Result<Vec<_>, _>>()?;
        let flags = fcntl_getfl(&output).map_err(|e| e.to_string())?;
        let pipe = std::fs::File::from(rustix::io::dup(&output).map_err(|e| e.to_string())?);
        fcntl_setfl(&output, flags | OFlags::NONBLOCK).map_err(|e| e.to_string())?;
        let expected_frames = seconds as usize * 16_000;
        let result = forward_pcm(
            inputs,
            pipe,
            Duration::from_secs(u64::from(seconds) + 1),
            expected_frames * sample_bytes,
            sample_bytes,
            authorize,
            || Ok(false),
        );
        let restored = fcntl_setfl(&output, flags).map_err(|e| e.to_string());
        result.and_then(|frames| {
            restored?;
            if frames != expected_frames {
                return Err("audio input ended before the authorized stream finished".into());
            }
            Ok(frames)
        })
    }
}

#[cfg(unix)]
struct MediaChild(std::process::Child);

#[cfg(unix)]
impl Drop for MediaChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
impl MeetingDevices {
    pub fn play(
        &self,
        seconds: u32,
        controlled: bool,
        mut authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<usize, String> {
        use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
        use std::io::IsTerminal;
        let input = std::io::stdin().lock();
        if input.is_terminal() {
            return Err("PCM playback requires redirected stdin".into());
        }
        if !self.driver.describe().verbs.iter().any(|verb| verb == PLAY) {
            return Err("the device driver does not declare playback".into());
        }
        let flags = fcntl_getfl(&input).map_err(|error| error.to_string())?;
        let source =
            std::fs::File::from(rustix::io::dup(&input).map_err(|error| error.to_string())?);
        fcntl_setfl(&input, flags | OFlags::NONBLOCK).map_err(|error| error.to_string())?;
        let result = run_playback(source, controlled, seconds, &mut authorize, || {
            self.command(&self.job(PLAY))
        });
        let restored = fcntl_setfl(&input, flags).map_err(|error| error.to_string());
        result.and_then(|samples| restored.map(|()| samples))
    }
}

#[cfg(unix)]
fn run_playback(
    mut source: impl Read,
    controlled: bool,
    seconds: u32,
    authorize: &mut impl FnMut() -> Result<(), String>,
    command: impl Fn() -> Result<Command, String>,
) -> Result<usize, String> {
    use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
    use std::io::{self, Write};
    let deadline = Instant::now() + Duration::from_secs(u64::from(seconds));
    let mut recheck = Instant::now();
    let mut check = || {
        let now = Instant::now();
        if now >= deadline {
            return Err("playback exceeded its authorized duration".into());
        }
        if now >= recheck {
            authorize()?;
            recheck = now + Duration::from_millis(100);
        }
        Ok::<(), String>(())
    };
    let retry = |error: &io::Error| {
        matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
        )
    };
    let pause = || std::thread::sleep(Duration::from_millis(5));
    let mut read = |bytes: &mut [u8],
                    full: bool,
                    player: &mut Option<(MediaChild, std::process::ChildStdin)>,
                    check: &mut dyn FnMut() -> Result<(), String>|
     -> Result<usize, String> {
        let mut offset = 0;
        while offset < bytes.len() {
            check()?;
            if let Some((child, _)) = player {
                if child
                    .0
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
                {
                    return Err("audio playback backend exited before input finished".into());
                }
            }
            match source.read(&mut bytes[offset..]) {
                Ok(0) if full && offset != 0 => return Err("incomplete playback packet".into()),
                Ok(0) => break,
                Ok(size) => {
                    offset += size;
                    if !full {
                        break;
                    }
                }
                Err(error) if retry(&error) => pause(),
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(offset)
    };

    let mut player: Option<(MediaChild, std::process::ChildStdin)> = None;
    let mut pcm = [0; 640];
    let mut count = 0;
    loop {
        let size = if controlled {
            let mut header = [0; 2];
            if read(&mut header, true, &mut player, &mut check)? == 0 {
                return Err("playback control closed without a finish packet".into());
            }
            let size = usize::from(u16::from_le_bytes(header));
            if size == usize::from(u16::MAX) {
                break;
            }
            if size == 0 {
                // Kill before closing the writer so the old backend cannot drain its queue.
                drop(player.take());
                continue;
            }
            if size > pcm.len()
                || !size.is_multiple_of(2)
                || read(&mut pcm[..size], true, &mut player, &mut check)? != size
            {
                return Err("invalid playback PCM packet".into());
            }
            size
        } else {
            let size = read(&mut pcm, false, &mut player, &mut check)?;
            if size == 0 {
                break;
            }
            size
        };
        count += size;
        if count > seconds as usize * 32000 {
            return Err("playback exceeded its authorized sample count".into());
        }
        if player.is_none() {
            let mut child = MediaChild(
                command()?
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|error| format!("could not start playback backend: {error}"))?,
            );
            let pipe = child.0.stdin.take().ok_or("missing playback pipe")?;
            let flags = fcntl_getfl(&pipe).map_err(|error| error.to_string())?;
            fcntl_setfl(&pipe, flags | OFlags::NONBLOCK).map_err(|error| error.to_string())?;
            player = Some((child, pipe));
        }
        let (_, pipe) = player.as_mut().ok_or("missing playback process")?;
        let mut sent = 0;
        let write_deadline = (Instant::now() + Duration::from_millis(400)).min(deadline);
        while sent < size {
            check()?;
            if Instant::now() >= write_deadline {
                return Err("playback backend stopped accepting PCM".into());
            }
            match pipe.write(&pcm[sent..size]) {
                Ok(0) => return Err("playback backend stopped accepting PCM".into()),
                Ok(bytes) => sent += bytes,
                Err(error) if retry(&error) => pause(),
                Err(error) => return Err(error.to_string()),
            }
        }
    }
    if !count.is_multiple_of(2) {
        return Err("playback input ended mid-sample".into());
    }
    if let Some((mut child, pipe)) = player {
        drop(pipe);
        loop {
            check()?;
            if let Some(status) = child.0.try_wait().map_err(|error| error.to_string())? {
                if !status.success() {
                    return Err("audio playback backend failed".into());
                }
                break;
            }
            pause();
        }
    }
    authorize()?;
    Ok(count / 2)
}

#[cfg(unix)]
struct CapturePipe {
    child: MediaChild,
    stdout: std::process::ChildStdout,
    frame: [u8; 640],
    filled: usize,
    eof: bool,
}

#[cfg(unix)]
impl CapturePipe {
    fn start(mut command: Command) -> Result<Self, String> {
        use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
        let mut child = MediaChild(
            command
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| format!("could not start audio stream: {error}"))?,
        );
        let stdout = child.0.stdout.take().ok_or("missing capture pipe")?;
        let flags = fcntl_getfl(&stdout).map_err(|error| error.to_string())?;
        fcntl_setfl(&stdout, flags | OFlags::NONBLOCK).map_err(|error| error.to_string())?;
        Ok(Self {
            child,
            stdout,
            frame: [0; 640],
            filled: 0,
            eof: false,
        })
    }

    fn fill(&mut self) -> std::io::Result<()> {
        while self.filled < self.frame.len() && !self.eof {
            match self.stdout.read(&mut self.frame[self.filled..]) {
                Ok(0) => self.eof = true,
                Ok(bytes) => self.filled += bytes,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn read_capture(inputs: &mut [CapturePipe], output: &mut [u8]) -> std::io::Result<usize> {
    use std::io::{Error, ErrorKind};
    let [left, right] = inputs else {
        return inputs[0].stdout.read(output);
    };
    left.fill()?;
    right.fill()?;
    if [(&*left), (&*right)]
        .iter()
        .any(|input| !input.eof && input.filled < input.frame.len())
    {
        return Err(ErrorKind::WouldBlock.into());
    }
    if left.filled != right.filled || !left.filled.is_multiple_of(2) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "audio devices returned different PCM frame counts",
        ));
    }
    let length = left.filled * 2;
    for (index, stereo) in output[..length]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let offset = index * 2;
        stereo[..2].copy_from_slice(&left.frame[offset..offset + 2]);
        stereo[2..].copy_from_slice(&right.frame[offset..offset + 2]);
    }
    left.filled = 0;
    right.filled = 0;
    Ok(length)
}

#[cfg(unix)]
fn forward_pcm(
    mut inputs: Vec<CapturePipe>,
    mut output: impl std::io::Write,
    timeout: Duration,
    max: usize,
    sample_bytes: usize,
    mut authorize: impl FnMut() -> Result<(), String>,
    mut finish: impl FnMut() -> Result<bool, String>,
) -> Result<usize, String> {
    use std::io;
    let deadline = Instant::now() + timeout;
    let mut recheck = Instant::now();
    let mut emitted = 0;
    let mut storage = [0; 1280];
    let frame = &mut storage[..320 * sample_bytes];
    let mut filled = 0;
    let mut sent = 0;
    let mut eof = false;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err("audio stream exceeded its time limit".into());
        }
        if now >= recheck {
            if finish()? {
                // Closed early: hand on what was read, end the inputs (dropped), no more.
                while sent < filled {
                    match output.write(&frame[sent..filled]) {
                        Ok(0) => break,
                        Ok(written) => sent += written,
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                            ) && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(error) => return Err(format!("audio consumer disconnected: {error}")),
                    }
                }
                return Ok((emitted + sent) / sample_bytes);
            }
            authorize()?;
            recheck = now + Duration::from_millis(100);
        }
        if filled == frame.len() || (eof && filled > 0) {
            match output.write(&frame[sent..filled]) {
                Ok(0) => return Err("audio consumer stopped accepting PCM".into()),
                Ok(written) => {
                    sent += written;
                    if sent == filled {
                        emitted += filled;
                        filled = 0;
                        sent = 0;
                    }
                    continue;
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(format!("audio consumer disconnected: {error}")),
            }
        } else if !eof {
            match read_capture(&mut inputs, &mut frame[filled..]) {
                Ok(0) => {
                    if !filled.is_multiple_of(sample_bytes) {
                        return Err("capture ended with incomplete PCM".into());
                    }
                    eof = true;
                    continue;
                }
                Ok(read) => {
                    filled += read;
                    if emitted + filled > max {
                        return Err("backend exceeded the authorized PCM byte count".into());
                    }
                    continue;
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(error.to_string()),
            }
        } else {
            let mut done = true;
            for input in &mut inputs {
                match input
                    .child
                    .0
                    .try_wait()
                    .map_err(|error| error.to_string())?
                {
                    Some(status) if status.success() => {}
                    Some(_) => return Err("device stream failed or returned no PCM".into()),
                    None => done = false,
                }
            }
            if done {
                if emitted == 0 {
                    return Err("device stream failed or returned no PCM".into());
                }
                authorize()?;
                return Ok(emitted / sample_bytes);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpt_adapter::driver::meeting_audio::AvFoundation;
    use cpt_adapter::driver::{DriverDescribe, Plan};

    struct ChangedPlan;

    impl Driver for ChangedPlan {
        fn describe(&self) -> DriverDescribe {
            AvFoundation.describe()
        }

        fn plan(&self, job: &Job) -> Result<Plan, String> {
            let mut plan = AvFoundation.plan(job)?;
            plan.steps[0].args.push("file:/tmp/unapproved.wav".into());
            Ok(plan)
        }
    }

    #[test]
    fn device_diagnostics_are_mapped_without_exposing_backend_output() {
        assert_eq!(
            device_failure("Selected framerate (30.000000) is not supported by the device."),
            "camera does not support the configured frame rate"
        );
        assert_eq!(
            device_failure("Error opening input: Permission denied"),
            "the operating system refused device access"
        );
    }

    #[cfg(unix)]
    #[test]
    fn saved_capture_stops_when_its_authorization_is_revoked() {
        let mut checks = 0;
        let mut authorize = || {
            checks += 1;
            if checks >= 3 {
                Err("capture authorization revoked".into())
            } else {
                Ok(())
            }
        };
        let mut command = Command::new("/bin/sleep");
        command.arg("10");
        let error =
            collect(command, false, 4096, Duration::from_secs(3), &mut authorize).unwrap_err();
        assert_eq!(error, "capture authorization revoked");

        checks = 0;
        let authorize = || {
            checks += 1;
            if checks >= 2 {
                Err("capture authorization revoked".into())
            } else {
                Ok(())
            }
        };
        let mut command = Command::new("/bin/sleep");
        command.arg("10");
        let input = CapturePipe::start(command).unwrap();
        let mut pcm = Vec::new();
        let error = forward_pcm(
            vec![input],
            &mut pcm,
            Duration::from_secs(3),
            4096,
            4,
            authorize,
            || Ok(false),
        )
        .unwrap_err();
        assert_eq!(error, "capture authorization revoked");
        assert!(pcm.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_capture_closed_early_keeps_what_it_read_and_ends_the_input() {
        // The input gives 0.1 s of PCM, says so (a file), and would run on for 20 s.
        let t = tempfile::tempdir().unwrap();
        let mark = t.path().join("given");
        let slow = || {
            let _ = std::fs::remove_file(&mark);
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &format!("head -c 6400 /dev/zero; touch {}; exec sleep 20", mark.display())]);
            command
        };
        // Closed once the input has given it (and a moment for the pipe).
        let closed = || {
            let given = mark.exists();
            if given {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(given)
        };
        let started = Instant::now();
        let mut pcm = Vec::new();
        let frames = forward_pcm(vec![CapturePipe::start(slow()).unwrap()], &mut pcm, Duration::from_secs(15), 1 << 20, 4, || Ok(()), closed).unwrap();
        assert_eq!((frames, pcm.len()), (1600, 6400));
        assert!(started.elapsed() < Duration::from_secs(12), "closed long before the input's 20 s");
        let started = Instant::now();
        let bytes = collect_until(slow(), false, 1 << 20, Duration::from_secs(15), || Ok(()), closed).unwrap();
        assert_eq!(bytes.len(), 6400);
        assert!(started.elapsed() < Duration::from_secs(12));
        // Not closed: a revocation still keeps nothing.
        let error = collect_until(slow(), false, 1 << 20, Duration::from_secs(15), || Err("revoked".into()), || Ok(false)).unwrap_err();
        assert_eq!(error, "revoked");
    }

    #[cfg(unix)]
    #[test]
    fn keeping_awake_lasts_while_its_guard_does() {
        let t = tempfile::tempdir().unwrap();
        let stub = t.path().join("awake");
        let note = t.path().join("on");
        std::fs::write(&stub, format!("#!/bin/sh\necho \"$$ $*\" > {}\nexec sleep 30\n", note.display())).unwrap();
        Command::new("chmod").arg("+x").arg(&stub).status().unwrap();
        let backend = MeetingDevices { driver: Box::new(AvFoundation), reference: Box::new(AvFoundation), host: Host { os: "darwin".into(), ..Host::default() }, programs: BTreeMap::new() };
        let guard = backend.keep_awake(&stub).unwrap().expect("the built-in driver keeps awake");
        let pid = guard.id();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !note.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let line = std::fs::read_to_string(&note).unwrap();
        assert_eq!(line.trim(), format!("{pid} -i -w {}", std::process::id()));
        let alive = |pid: u32| Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().unwrap().success();
        assert!(alive(pid));
        drop(guard);
        assert!(!alive(pid), "the keep-awake program ends with its guard");
        assert!(backend.keep_awake(Path::new("relative")).is_err());
        assert_eq!(backend.segment_limit(), SEGMENT_SECONDS_MAX);
        let old = MeetingDevices { driver: Box::new(Legacy), reference: Box::new(AvFoundation), host: backend.host.clone(), programs: BTreeMap::new() };
        assert_eq!(old.segment_limit(), SEGMENT_SECONDS_LEGACY);
        assert!(old.keep_awake(&stub).unwrap().is_none());
    }

    /// A driver built before segments of 300 s and keeping awake.
    struct Legacy;

    impl Driver for Legacy {
        fn describe(&self) -> DriverDescribe {
            let mut describe = AvFoundation.describe();
            describe.verbs.retain(|v| v != SEGMENTS_300 && v != KEEP_AWAKE);
            describe
        }

        fn plan(&self, job: &Job) -> Result<Plan, String> {
            AvFoundation.plan(job)
        }
    }

    #[test]
    fn changed_device_plan_is_rejected_before_any_command_runs() {
        let backend = MeetingDevices {
            driver: Box::new(ChangedPlan),
            reference: Box::new(AvFoundation),
            host: Host {
                os: "darwin".into(),
                ..Host::default()
            },
            programs: BTreeMap::from([("ffmpeg".to_owned(), PathBuf::from("/never/run"))]),
        };
        let job = backend.job(INVENTORY);
        assert!(backend
            .command(&job)
            .unwrap_err()
            .contains("unauthorized command plan"));
    }
}
