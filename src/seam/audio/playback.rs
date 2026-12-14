//! The same framing, budget and authority apply to both playback outputs.
use super::CaptureDevices;
use cpt_adapter::driver::media::{PlaybackOutput, PLAY};
use std::io::{self, IsTerminal, Read};
use std::time::{Duration, Instant};

impl CaptureDevices {
    pub(crate) fn playback_outputs() -> Result<serde_json::Value, String> {
        #[cfg(feature = "cpal-playback")]
        {
            cpt_cpal::playback::outputs()
        }
        #[cfg(not(feature = "cpal-playback"))]
        {
            Err("CPAL output inventory requires building cpt with --features cpal-playback".into())
        }
    }

    #[cfg(unix)]
    pub fn play(&self, seconds: u32, controlled: bool, authorize: impl FnMut() -> Result<(), String>) -> Result<usize, String> {
        self.play_with(&PlaybackOutput::default(), seconds, controlled, false, authorize).map(|(frames, _)| frames)
    }

    pub(crate) fn play_with(
        &self,
        backend: &PlaybackOutput,
        seconds: u32,
        controlled: bool,
        metered: bool,
        mut authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<(usize, Option<serde_json::Value>), String> {
        if io::stdin().is_terminal() {
            return Err("PCM playback requires redirected stdin".into());
        }
        if !self.driver.describe().verbs.iter().any(|verb| verb == PLAY) {
            return Err("the device driver does not declare playback".into());
        }
        let mut player = self.output(backend, metered)?;
        let frames = with_input(|source| run_playback(source, controlled, seconds, &mut authorize, player.as_mut()))?;
        Ok((frames, player.report()))
    }

    fn output<'a>(&'a self, backend: &'a PlaybackOutput, _metered: bool) -> Result<Box<dyn Output + 'a>, String> {
        match backend {
            #[cfg(unix)]
            PlaybackOutput::Ffplay => Ok(Box::new(Process { devices: self, child: None })),
            #[cfg(not(unix))]
            PlaybackOutput::Ffplay => Err("external playback requires the Unix PCM host seam".into()),
            #[cfg(feature = "cpal-playback")]
            PlaybackOutput::Cpal { device_id, volume_percent } => {
                Ok(Box::new(cpt_cpal::playback::Player::new(device_id.as_deref(), volume_percent.unwrap_or(100), _metered)?))
            }
            #[cfg(not(feature = "cpal-playback"))]
            PlaybackOutput::Cpal { .. } => Err("CPAL output requires building cpt with --features cpal-playback".into()),
        }
    }
}

#[cfg(unix)]
fn with_input(run: impl FnOnce(&mut dyn Read) -> Result<usize, String>) -> Result<usize, String> {
    use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
    let input = io::stdin().lock();
    let flags = fcntl_getfl(&input).map_err(|error| error.to_string())?;
    let mut source = std::fs::File::from(rustix::io::dup(&input).map_err(|error| error.to_string())?);
    fcntl_setfl(&input, flags | OFlags::NONBLOCK).map_err(|error| error.to_string())?;
    let result = run(&mut source);
    let restored = fcntl_setfl(&input, flags).map_err(|error| error.to_string());
    result.and_then(|samples| restored.map(|()| samples))
}

// A redirected Windows pipe can block indefinitely. Only the short-lived CLI's
// reader thread may block. The playback owner must keep checking revocation.
#[cfg(not(unix))]
fn with_input(run: impl FnOnce(&mut dyn Read) -> Result<usize, String>) -> Result<usize, String> {
    use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
    struct Input(Receiver<io::Result<Vec<u8>>>, io::Cursor<Vec<u8>>);
    impl Read for Input {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            if self.1.position() == self.1.get_ref().len() as u64 {
                self.1 = io::Cursor::new(match self.0.try_recv() {
                    Ok(chunk) => chunk?,
                    Err(TryRecvError::Empty) => return Err(io::ErrorKind::WouldBlock.into()),
                    Err(TryRecvError::Disconnected) => return Err(io::ErrorKind::BrokenPipe.into()),
                });
            }
            self.1.read(bytes)
        }
    }
    let (tx, rx) = sync_channel(2);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        let mut buf = [0; cpt_client::pcm::FRAME_BYTES];
        loop {
            let part = input.read(&mut buf).map(|n| buf[..n].to_vec());
            let end = !matches!(&part, Ok(data) if !data.is_empty());
            if tx.send(part).is_err() || end {
                break;
            }
        }
    });
    run(&mut Input(rx, io::Cursor::default()))
}

type Check<'a> = dyn FnMut() -> Result<(), String> + 'a;

trait Output {
    fn report(&self) -> Option<serde_json::Value> {
        None
    }
    fn check(&mut self) -> Result<(), String>;
    fn write(&mut self, pcm: &[u8], check: &mut Check<'_>) -> Result<(), String>;
    fn reset(&mut self);
    fn finish(&mut self, check: &mut Check<'_>) -> Result<(), String>;
}

/// The CPAL device driver's player, as one of the outputs.
#[cfg(feature = "cpal-playback")]
impl Output for cpt_cpal::playback::Player<'_> {
    fn report(&self) -> Option<serde_json::Value> {
        cpt_cpal::playback::Player::report(self)
    }
    fn check(&mut self) -> Result<(), String> {
        cpt_cpal::playback::Player::check(self)
    }
    fn write(&mut self, pcm: &[u8], check: &mut Check<'_>) -> Result<(), String> {
        cpt_cpal::playback::Player::write(self, pcm, check)
    }
    fn reset(&mut self) {
        cpt_cpal::playback::Player::reset(self)
    }
    fn finish(&mut self, check: &mut Check<'_>) -> Result<(), String> {
        cpt_cpal::playback::Player::finish(self, check)
    }
}

fn retry(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted)
}

fn pause() {
    std::thread::sleep(Duration::from_millis(5));
}

fn run_playback(
    source: &mut dyn Read,
    controlled: bool,
    seconds: u32,
    authorize: &mut impl FnMut() -> Result<(), String>,
    player: &mut dyn Output,
) -> Result<usize, String> {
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
    let mut read = |bytes: &mut [u8], full: bool, player: &mut dyn Output, check: &mut dyn FnMut() -> Result<(), String>| -> Result<usize, String> {
        let mut offset = 0;
        while offset < bytes.len() {
            check()?;
            player.check()?;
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

    let mut pcm = [0; cpt_client::pcm::FRAME_BYTES];
    let mut count = 0;
    loop {
        let size = if controlled {
            let mut header = [0; 2];
            if read(&mut header, true, player, &mut check)? == 0 {
                return Err("playback control closed without a finish packet".into());
            }
            let size = usize::from(u16::from_le_bytes(header));
            if size == usize::from(u16::MAX) {
                break;
            }
            if size == 0 {
                player.reset();
                continue;
            }
            if size > pcm.len() || !size.is_multiple_of(2) || read(&mut pcm[..size], true, player, &mut check)? != size {
                return Err("invalid playback PCM packet".into());
            }
            size
        } else {
            let size = read(&mut pcm, false, player, &mut check)?;
            if size == 0 {
                break;
            }
            if size % 2 != 0 {
                if read(&mut pcm[size..size + 1], true, player, &mut check)? == 0 {
                    return Err("playback input ended mid-sample".into());
                }
                size + 1
            } else {
                size
            }
        };
        count += size;
        if count > seconds as usize * cpt_client::pcm::SAMPLE_RATE as usize * 2 {
            return Err("playback exceeded its authorized sample count".into());
        }
        player.write(&pcm[..size], &mut check)?;
    }
    player.finish(&mut check)?;
    authorize()?;
    Ok(count / 2)
}

#[cfg(unix)]
struct Process<'a> {
    devices: &'a CaptureDevices,
    child: Option<(super::MediaChild, std::process::ChildStdin)>,
}

#[cfg(unix)]
impl Output for Process<'_> {
    fn check(&mut self) -> Result<(), String> {
        if let Some((child, _)) = &mut self.child {
            if child.0.try_wait().map_err(|error| error.to_string())?.is_some() {
                return Err("audio playback backend exited before input finished".into());
            }
        }
        Ok(())
    }
    fn reset(&mut self) {
        // Kill before closing the writer so the old backend cannot drain its queue.
        drop(self.child.take());
    }
    fn write(&mut self, pcm: &[u8], check: &mut Check<'_>) -> Result<(), String> {
        use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
        use std::io::Write;
        use std::process::Stdio;
        if self.child.is_none() {
            let mut child = super::MediaChild(
                self.devices
                    .command(&self.devices.job(PLAY))?
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|error| format!("could not start playback backend: {error}"))?,
            );
            let pipe = child.0.stdin.take().ok_or("missing playback pipe")?;
            let flags = fcntl_getfl(&pipe).map_err(|error| error.to_string())?;
            fcntl_setfl(&pipe, flags | OFlags::NONBLOCK).map_err(|error| error.to_string())?;
            self.child = Some((child, pipe));
        }
        let (_, pipe) = self.child.as_mut().ok_or("missing playback process")?;
        let mut sent = 0;
        let write_deadline = Instant::now() + Duration::from_millis(400);
        while sent < pcm.len() {
            check()?;
            if Instant::now() >= write_deadline {
                return Err("playback backend stopped accepting PCM".into());
            }
            match pipe.write(&pcm[sent..]) {
                Ok(0) => return Err("playback backend stopped accepting PCM".into()),
                Ok(bytes) => sent += bytes,
                Err(error) if retry(&error) => pause(),
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(())
    }
    fn finish(&mut self, check: &mut Check<'_>) -> Result<(), String> {
        if let Some((mut child, pipe)) = self.child.take() {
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        packets: Vec<Vec<u8>>,
        resets: usize,
        finished: bool,
    }
    impl Output for Fake {
        fn check(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn write(&mut self, pcm: &[u8], check: &mut Check<'_>) -> Result<(), String> {
            check()?;
            self.packets.push(pcm.to_vec());
            Ok(())
        }
        fn reset(&mut self) {
            self.resets += 1;
        }
        fn finish(&mut self, check: &mut Check<'_>) -> Result<(), String> {
            check()?;
            self.finished = true;
            Ok(())
        }
    }

    #[test]
    fn explicit_native_settings_never_fall_back_to_external_playback() {
        let devices = CaptureDevices::here(std::path::Path::new("."), None, &Default::default(), false).unwrap();
        let valid: PlaybackOutput = serde_json::from_str(r#"{"backend":"cpal","volume_percent":22}"#).unwrap();
        assert_eq!(devices.output(&valid, false).is_ok(), cfg!(feature = "cpal-playback"));
        let invalid: PlaybackOutput = serde_json::from_str(r#"{"backend":"cpal","volume_percent":101}"#).unwrap();
        assert!(devices.output(&invalid, false).is_err());
        assert!(serde_json::from_str::<PlaybackOutput>(r#"{"backend":"cpal","volum":10}"#).is_err());
    }

    #[test]
    fn controlled_finish_and_cancel_are_distinct() {
        let mut out = Fake::default();
        let mut wire = &[2, 0, 3, 4, 0, 0, 2, 0, 5, 6, 255, 255][..];
        assert_eq!(run_playback(&mut wire, true, 1, &mut || Ok(()), &mut out).unwrap(), 2);
        assert_eq!(out.packets, [vec![3, 4], vec![5, 6]]);
        assert_eq!(out.resets, 1);
        assert!(out.finished);
    }

    #[test]
    fn rejects_incomplete_or_ungranted_playback() {
        for (mut bytes, controlled) in [(&[2, 0, 1, 2][..], true), (&[1, 0, 2][..], true), (&[2, 0, 1][..], true), (&[1][..], false)] {
            let mut out = Fake::default();
            assert!(run_playback(&mut bytes, controlled, 1, &mut || Ok(()), &mut out).is_err());
            assert!(!out.finished);
        }
        let mut out = Fake::default();
        assert!(run_playback(&mut &[1, 2][..], false, 1, &mut || Err("revoked".into()), &mut out).is_err());
        assert!(out.packets.is_empty());
    }
}
