//! Audio capture, streaming and playback. Driver approval and inventory are shared with cameras.
use super::media::{collect_until, named};
#[cfg(unix)]
use super::media::{ended_by_stop, RECHECK};
pub use super::media::{program_settings, programs, Awake, CaptureDevices, Definition, Input};
use cpt_adapter::driver::media::{CAPTURE, CAPTURE_MONO, SEGMENTS_300, SEGMENT_SECONDS_LEGACY, SEGMENT_SECONDS_MAX};
#[cfg(unix)]
use std::io::Read;
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
mod input;
mod playback;

/// Whether this cpt can open the CPAL device driver's inputs, and its outputs.
pub(crate) fn native() -> (bool, bool) {
    #[cfg(any(feature = "cpal-input", feature = "cpal-playback"))]
    let devices = cpt_cpal::AVAILABLE;
    #[cfg(not(any(feature = "cpal-input", feature = "cpal-playback")))]
    let devices = false;
    (devices && cfg!(feature = "cpal-input"), devices && cfg!(feature = "cpal-playback"))
}

impl CaptureDevices {
    /// The longest segment this driver plans at once: 300 s when it declares so, else the
    /// 60 s every earlier driver plans.
    pub fn segment_limit(&self) -> u32 {
        if self.driver.describe().verbs.iter().any(|verb| verb == SEGMENTS_300) {
            SEGMENT_SECONDS_MAX
        } else {
            SEGMENT_SECONDS_LEGACY
        }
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
            return Err(format!("the capture-audio device driver captures at most {} s at once (it does not declare {SEGMENTS_300}): rebuild it from this cpt, or set segment_seconds to {} or less", self.segment_limit(), self.segment_limit()));
        }
        #[cfg(unix)]
        if self.can_stream_mono() {
            let inputs = self.split_commands(false, microphone, loopback, seconds)?.into_iter().map(CapturePipe::start).collect::<Result<Vec<_>, _>>()?;
            let mut pcm = Vec::new();
            forward_pcm(inputs, &mut pcm, timeout, max, 4, authorize, finish)?;
            return Ok(pcm);
        }
        collect_until(self.capture_command(false, microphone, loopback, seconds)?, false, max, timeout, authorize, finish)
    }

    fn capture_command(&self, live: bool, microphone: &Input, loopback: &Input, seconds: u32) -> Result<Command, String> {
        if microphone.index == loopback.index {
            return Err("microphone and loopback must be different inputs".into());
        }
        let mut job = self.job(CAPTURE);
        if live && seconds > SEGMENT_SECONDS_MAX {
            job.options.insert("live".into(), "true".into());
        }
        job.options.extend([
            ("microphone".into(), microphone.index.to_string()),
            ("loopback".into(), loopback.index.to_string()),
            ("seconds".into(), seconds.to_string()),
        ]);
        named(&mut job, "microphone", microphone);
        named(&mut job, "loopback", loopback);
        self.command(&job)
    }
}
impl CaptureDevices {
    #[cfg(unix)]
    pub fn stream(&self, microphone: &Input, loopback: &Input, seconds: u32, authorize: impl FnMut() -> Result<(), String>) -> Result<usize, String> {
        if self.can_stream_mono() {
            return Self::stream_commands(self.split_commands(true, microphone, loopback, seconds)?, seconds, 4, authorize);
        }
        Self::stream_command(self.capture_command(true, microphone, loopback, seconds)?, seconds, 4, authorize)
    }

    #[cfg(unix)]
    pub fn stream_mono(&self, input: &Input, seconds: u32, authorize: impl FnMut() -> Result<(), String>) -> Result<usize, String> {
        if !self.can_stream_mono() {
            return Err("the device driver does not declare mono capture".into());
        }
        Self::stream_command(self.mono_command(true, input, seconds)?, seconds, 2, authorize)
    }

    fn can_stream_mono(&self) -> bool {
        self.driver.describe().verbs.iter().any(|verb| verb == CAPTURE_MONO)
    }

    #[cfg(unix)]
    fn mono_command(&self, live: bool, input: &Input, seconds: u32) -> Result<Command, String> {
        let mut job = self.job(CAPTURE_MONO);
        if live && seconds > SEGMENT_SECONDS_MAX {
            job.options.insert("live".into(), "true".into());
        }
        job.options.extend([("input".into(), input.index.to_string()), ("seconds".into(), seconds.to_string())]);
        named(&mut job, "input", input);
        self.command(&job)
    }

    #[cfg(unix)]
    fn split_commands(&self, live: bool, microphone: &Input, loopback: &Input, seconds: u32) -> Result<Vec<Command>, String> {
        if microphone.index == loopback.index {
            return Err("microphone and loopback must be different inputs".into());
        }
        Ok(vec![self.mono_command(live, microphone, seconds)?, self.mono_command(live, loopback, seconds)?])
    }

    #[cfg(unix)]
    fn stream_command(command: Command, seconds: u32, sample_bytes: usize, authorize: impl FnMut() -> Result<(), String>) -> Result<usize, String> {
        Self::stream_commands(vec![command], seconds, sample_bytes, authorize)
    }

    #[cfg(unix)]
    fn stream_commands(commands: Vec<Command>, seconds: u32, sample_bytes: usize, authorize: impl FnMut() -> Result<(), String>) -> Result<usize, String> {
        use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
        use std::io::IsTerminal;
        let output = std::io::stdout().lock();
        if output.is_terminal() {
            return Err("PCM stream requires redirected stdout".into());
        }
        let inputs = commands.into_iter().map(CapturePipe::start).collect::<Result<Vec<_>, _>>()?;
        let flags = fcntl_getfl(&output).map_err(|e| e.to_string())?;
        let pipe = std::fs::File::from(rustix::io::dup(&output).map_err(|e| e.to_string())?);
        fcntl_setfl(&output, flags | OFlags::NONBLOCK).map_err(|e| e.to_string())?;
        let expected_frames = seconds as usize * 16_000;
        let result =
            forward_pcm(inputs, pipe, Duration::from_secs(u64::from(seconds) + 1), expected_frames * sample_bytes, sample_bytes, authorize, || Ok(false));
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
struct CapturePipe {
    child: MediaChild,
    stdout: std::process::ChildStdout,
    frame: [u8; 640],
    filled: usize,
    /// All the bytes it gave.
    taken: usize,
    eof: bool,
}

#[cfg(unix)]
impl CapturePipe {
    fn start(mut command: Command) -> Result<Self, String> {
        use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
        let mut child =
            MediaChild(command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|error| format!("could not start audio stream: {error}"))?);
        let stdout = child.0.stdout.take().ok_or("missing capture pipe")?;
        let flags = fcntl_getfl(&stdout).map_err(|error| error.to_string())?;
        fcntl_setfl(&stdout, flags | OFlags::NONBLOCK).map_err(|error| error.to_string())?;
        Ok(Self { child, stdout, frame: [0; 640], filled: 0, taken: 0, eof: false })
    }

    fn fill(&mut self) -> std::io::Result<()> {
        while self.filled < self.frame.len() && !self.eof {
            match self.stdout.read(&mut self.frame[self.filled..]) {
                Ok(0) => self.eof = true,
                Ok(bytes) => {
                    self.filled += bytes;
                    self.taken += bytes;
                }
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
    if [(&*left), (&*right)].iter().any(|input| !input.eof && input.filled < input.frame.len()) {
        return Err(ErrorKind::WouldBlock.into());
    }
    let length = cpt_client::pcm::interleave(&[&left.frame[..left.filled], &right.frame[..right.filled]], output)
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "audio devices returned different PCM frame counts"))?;
    left.filled = 0;
    right.filled = 0;
    Ok(length)
}

/// Closed early: hand on what was read (the caller cuts a partial frame). The inputs end when
/// the caller drops them.
#[cfg(unix)]
fn hand_on(mut output: impl std::io::Write, rest: &[u8], deadline: Instant) -> Result<usize, String> {
    use std::io;
    let mut sent = 0;
    while sent < rest.len() {
        match output.write(&rest[sent..]) {
            Ok(0) => break,
            Ok(written) => sent += written,
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(error) => return Err(format!("audio consumer disconnected: {error}")),
        }
    }
    Ok(sent)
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
    // Whether the first end of an input was looked at (`media::ended_by_stop`).
    let mut ended = false;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err("audio stream exceeded its time limit".into());
        }
        if now >= recheck {
            if finish()? {
                return Ok((emitted + sent + hand_on(&mut output, &frame[sent..filled], deadline)?) / sample_bytes);
            }
            authorize()?;
            recheck = now + RECHECK;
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
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(error) => return Err(format!("audio consumer disconnected: {error}")),
            }
        } else if !eof {
            let read = read_capture(&mut inputs, &mut frame[filled..]);
            // The first end of an input short of its plan, or a read that fails: two programs
            // that die of the signal end apart or mid-frame, which fails below unless it was a
            // stop. An input that gave all it was planned to is not looked at (no settle).
            let failed = matches!(&read, Err(error) if !matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted));
            let short = match inputs.as_slice() {
                [_] => matches!(read, Ok(0)) && emitted + filled < max,
                all => all.iter().any(|input| input.eof && input.taken < max / all.len()),
            };
            if (failed || short) && !ended {
                ended = true;
                if ended_by_stop(&mut finish)? {
                    return Ok((emitted + sent + hand_on(&mut output, &frame[sent..filled], deadline)?) / sample_bytes);
                }
            }
            match read {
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
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(error) => return Err(error.to_string()),
            }
        } else {
            let mut done = true;
            for input in &mut inputs {
                match input.child.0.try_wait().map_err(|error| error.to_string())? {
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
    #[cfg(unix)]
    use crate::seam::media::collect;
    use crate::seam::media::device_failure;
    use cpt_adapter::driver::media::AvFoundation;
    #[cfg(unix)]
    use cpt_adapter::driver::media::KEEP_AWAKE;
    use cpt_adapter::driver::{media::INVENTORY, Driver, Host, Job};
    use cpt_adapter::driver::{DriverDescribe, Plan};
    #[cfg(unix)]
    use std::path::Path;
    use std::{collections::BTreeMap, path::PathBuf};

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
        assert_eq!(device_failure(b"Selected framerate (30.000000) is not supported by the device."), "camera does not support the configured frame rate");
        assert_eq!(device_failure(b"Error opening input: Permission denied"), "the operating system refused device access");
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
        let error = collect(command, false, 4096, Duration::from_secs(3), &mut authorize).unwrap_err();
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
        let error = forward_pcm(vec![input], &mut pcm, Duration::from_secs(3), 4096, 4, authorize, || Ok(false)).unwrap_err();
        assert_eq!(error, "capture authorization revoked");
        assert!(pcm.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn two_mono_inputs_become_one_stereo_stream_or_fail_when_they_differ() {
        let input = |bytes: &str| {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &format!("printf '{bytes}'")]);
            CapturePipe::start(command).unwrap()
        };
        let mut pcm = Vec::new();
        let inputs = vec![input("\\001\\002\\003\\004"), input("\\005\\006\\007\\010")];
        let frames = forward_pcm(inputs, &mut pcm, Duration::from_secs(5), 1024, 4, || Ok(()), || Ok(false)).unwrap();
        assert_eq!((frames, pcm), (2, vec![1, 2, 5, 6, 3, 4, 7, 8]));
        let inputs = vec![input("\\001\\002\\003\\004"), input("\\005\\006")];
        let error = forward_pcm(inputs, &mut Vec::new(), Duration::from_secs(5), 1024, 4, || Ok(()), || Ok(false)).unwrap_err();
        assert!(error.contains("different PCM frame counts"), "{error}");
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

    /// A stop that is set `late` after the program left `mark`, as the signal's flag is set by
    /// another thread while the program dies of the same signal.
    #[cfg(unix)]
    fn stop_after(mark: &Path, late: Duration) -> impl FnMut() -> Result<bool, String> + '_ {
        let mut seen = None::<Instant>;
        move || {
            if mark.exists() {
                seen.get_or_insert_with(Instant::now);
            }
            Ok(seen.is_some_and(|at| at.elapsed() >= late))
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_capture_program_that_ends_with_the_stop_closes_it_early_and_one_that_fails_alone_fails() {
        let t = tempfile::tempdir().unwrap();
        let mark = t.path().join("dead");
        // It gives 0.1 s of PCM and dies (not a success), as ffmpeg does of a signal.
        let dying = |script: &str| {
            let _ = std::fs::remove_file(&mark);
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &format!(r#"{script}; : > "$1"; exit 1"#), "capture"]).arg(&mark);
            command
        };
        // The flag comes 40 ms after the death: cpt sees the program gone first.
        let bytes =
            collect_until(dying("head -c 6400 /dev/zero"), false, 1 << 20, Duration::from_secs(10), || Ok(()), stop_after(&mark, Duration::from_millis(40)))
                .unwrap();
        assert_eq!(bytes.len(), 6400);
        let error = collect_until(dying("head -c 6400 /dev/zero"), false, 1 << 20, Duration::from_secs(10), || Ok(()), || Ok(false)).unwrap_err();
        assert_eq!(error, device_failure(b""));
        // A flag later than the settle is not a stop.
        let error =
            collect_until(dying("head -c 6400 /dev/zero"), false, 1 << 20, Duration::from_secs(10), || Ok(()), stop_after(&mark, Duration::from_secs(2)))
                .unwrap_err();
        assert_eq!(error, device_failure(b""));

        // Two mono programs: one dies mid-sample, the other ends whole.
        let pair = || {
            let mut partial = Command::new("/bin/sh");
            partial.args(["-c", "head -c 6401 /dev/zero; exit 1"]);
            let mut whole = Command::new("/bin/sh");
            whole.args(["-c", "head -c 6400 /dev/zero"]);
            vec![CapturePipe::start(partial).unwrap(), CapturePipe::start(whole).unwrap()]
        };
        // Either child can reach EOF first. Delay the stop by one poll after the
        // last complete stereo frame, independent of child scheduling.
        let pcm = tempfile::tempfile().unwrap();
        let mut complete = false;
        let stop = || {
            let previous = complete;
            complete = pcm.metadata().unwrap().len() == 12800;
            Ok(previous)
        };
        let frames = forward_pcm(pair(), &pcm, Duration::from_secs(10), 1 << 20, 4, || Ok(()), stop).unwrap();
        assert_eq!((frames, pcm.metadata().unwrap().len()), (3200, 12800));
        let error = forward_pcm(pair(), &mut Vec::new(), Duration::from_secs(10), 1 << 20, 4, || Ok(()), || Ok(false)).unwrap_err();
        assert!(error.contains("different PCM frame counts"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn after_a_stop_an_output_a_child_holds_fails_within_the_thread_wait() {
        let t = tempfile::tempdir().unwrap();
        let mark = t.path().join("given");
        // The capture program leaves a child holding `held` and waits.
        let wrapped = |held: &str| {
            let _ = std::fs::remove_file(&mark);
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &format!("head -c 6400 /dev/zero; sleep 4 {held} & touch {}; exec sleep 20", mark.display())]);
            command
        };
        let started = Instant::now();
        let error = collect_until(wrapped(""), false, 1 << 20, Duration::from_secs(15), || Ok(()), stop_after(&mark, Duration::ZERO)).unwrap_err();
        assert!(error.contains("did not end within 500 ms of the stop"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(3), "not waited out: {:?}", started.elapsed());
        // Only its standard error held: what was read is kept, without the diagnostics.
        let started = Instant::now();
        let bytes = collect_until(wrapped(">/dev/null"), false, 1 << 20, Duration::from_secs(15), || Ok(()), stop_after(&mark, Duration::ZERO)).unwrap();
        assert_eq!(bytes.len(), 6400);
        assert!(started.elapsed() < Duration::from_secs(3), "not waited out: {:?}", started.elapsed());
    }

    #[cfg(unix)]
    #[test]
    fn keeping_awake_lasts_while_its_guard_does() {
        let t = tempfile::tempdir().unwrap();
        let stub = t.path().join("awake-program");
        let note = t.path().join("awake");
        std::fs::write(&stub, include_str!("../../tests/support/keep-awake.sh")).unwrap();
        Command::new("chmod").arg("+x").arg(&stub).status().unwrap();
        let backend = CaptureDevices {
            driver: Box::new(AvFoundation),
            reference: Box::new(AvFoundation),
            host: Host { os: "darwin".into(), ..Host::default() },
            programs: BTreeMap::new(),
        };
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
        let old = CaptureDevices { driver: Box::new(Legacy), reference: Box::new(AvFoundation), host: backend.host.clone(), programs: BTreeMap::new() };
        assert_eq!(old.segment_limit(), SEGMENT_SECONDS_LEGACY);
        assert!(old.keep_awake(&stub).unwrap().is_none());
    }

    /// A driver built before segments of 300 s and keeping awake.
    #[cfg(unix)]
    struct Legacy;

    #[cfg(unix)]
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
        let backend = CaptureDevices {
            driver: Box::new(ChangedPlan),
            reference: Box::new(AvFoundation),
            host: Host { os: "darwin".into(), ..Host::default() },
            programs: BTreeMap::from([("ffmpeg".to_owned(), PathBuf::from("/never/run"))]),
        };
        let job = backend.job(INVENTORY);
        assert!(backend.command(&job).unwrap_err().contains("unauthorized command plan"));
    }
}
