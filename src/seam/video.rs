//! Frame sources and a bounded, silent MP4 sink. No event policy or file destinations.
use super::media::{named, CaptureDevices, Input};
use cpt_adapter::driver::media::{CAMERA_VIDEO, ENCODE_VIDEO};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

struct Worker(Child);
impl Worker {
    fn start(mut command: Command, pipe: bool) -> Result<Self, String> {
        command.stdin(if pipe { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::null());
        crate::platform::isolate(&mut command);
        command.spawn().map(Self).map_err(|e| format!("could not start video backend: {e}"))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            crate::platform::stop(self.0.id(), crate::platform::Stop::Tree);
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn camera_frame(r: &mut impl BufRead) -> Result<Vec<u8>, String> {
    let mut length = None;
    for _ in 0..8 {
        let mut line = String::new();
        let n = r.take(256).read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 || !line.ends_with('\n') {
            return Err("camera stream ended or has an invalid frame header".into());
        }
        if let Some((_, value)) = line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
            length = value.trim().parse::<usize>().ok();
        }
        if line.trim().is_empty() && length.is_some() {
            let size = length.filter(|n| (1..=16 * 1024 * 1024).contains(n)).ok_or("camera frame too large")?;
            let mut bytes = vec![0; size];
            r.read_exact(&mut bytes).map_err(|e| e.to_string())?;
            super::visual::validate_image(&bytes, "jpg", false)?;
            return Ok(bytes);
        }
    }
    Err("invalid camera frame header".into())
}

pub(crate) struct Frame {
    pub received: Instant,
    pub bytes: Arc<Vec<u8>>,
}

pub(crate) struct Source {
    worker: Option<Worker>,
    cancel: Arc<AtomicBool>,
    reader: Option<thread::JoinHandle<()>>,
    latest: Arc<Mutex<Option<Result<Frame, String>>>>,
    ready: mpsc::Receiver<()>,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let window = self.worker.take().is_none();
        if let Some(reader) = self.reader.take() {
            if window || reader.is_finished() {
                let _ = reader.join();
            }
        }
    }
}
impl Source {
    fn start(worker: Option<Worker>, mut next: impl FnMut(&AtomicBool) -> Result<Vec<u8>, String> + Send + 'static) -> Self {
        // Keep reading during encoder rollover. Only the latest frame is
        // useful when the consumer resumes. A terminal error replaces it.
        let (send, ready) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(None));
        let slot = latest.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let reader = thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                let frame = next(&stop).map(|bytes| Frame { received: Instant::now(), bytes: Arc::new(bytes) });
                let failed = frame.is_err();
                let old = slot.lock().unwrap().replace(frame);
                drop(old);
                if matches!(send.try_send(()), Err(mpsc::TrySendError::Disconnected(_))) || failed {
                    break;
                }
            }
        });
        Self { worker, cancel, reader: Some(reader), latest, ready }
    }
    pub fn poll(&self, wait: Duration) -> Result<Option<Frame>, String> {
        match self.ready.recv_timeout(wait) {
            Ok(()) => self.latest.lock().unwrap().take().transpose(),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(_) => Err("video source stopped".into()),
        }
    }
    pub fn camera(devices: &CaptureDevices, input: &Input, fps: Option<u32>, seconds: u32) -> Result<Self, String> {
        let mut job = devices.job(CAMERA_VIDEO);
        named(&mut job, "camera", input);
        job.options.insert("camera".into(), input.index.to_string());
        job.options.insert("live".into(), "true".into());
        job.options.insert("seconds".into(), seconds.to_string());
        if let Some(fps) = fps {
            job.options.insert("camera_fps".into(), fps.to_string());
        }
        let mut worker = Worker::start(devices.command(&job)?, false)?;
        let mut pipe = BufReader::new(worker.0.stdout.take().unwrap());
        Ok(Self::start(Some(worker), move |_| camera_frame(&mut pipe)))
    }
    pub fn window(backend: super::Backend, app: String, title: String, deadline: Instant) -> Self {
        let mut id = None;
        let mut due = Instant::now();
        Self::start(None, move |stop| {
            let check = || if stop.load(Ordering::Acquire) || Instant::now() >= deadline { Err("window recording ended".into()) } else { Ok(()) };
            while Instant::now() < due {
                check()?;
                thread::sleep(Duration::from_millis(10));
            }
            check()?;
            // Absolute cadence avoids accumulating sleep and scheduler jitter.
            due = (due + Duration::from_millis(200)).max(Instant::now());
            let shot = super::snapshot::app_picture(&backend, &app, &title, Duration::from_secs(4), &check)?.ok_or("recording window mismatch")?;
            let window = shot.window.ok_or("missing recorded window")?;
            let current = window.id.ok_or("window video requires a stable window id")?;
            if window.title != title || id.get_or_insert(current.clone()) != &current {
                return Err("recording window changed".into());
            }
            Ok(shot.bytes)
        })
    }
}

const PUSH_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) struct Encoder {
    worker: Worker,
    send: Option<mpsc::SyncSender<Arc<Vec<u8>>>>,
    written: mpsc::Receiver<std::io::Result<()>>,
    result: mpsc::Receiver<Result<Vec<u8>, String>>,
}
impl Encoder {
    pub fn start(devices: &CaptureDevices, source: &str) -> Result<Self, String> {
        let mut job = devices.job(ENCODE_VIDEO);
        job.options.insert("source".into(), source.into());
        let mut worker = Worker::start(devices.command(&job)?, true)?;
        let mut stdin = worker.0.stdin.take().unwrap();
        let stdout = worker.0.stdout.take().unwrap();
        let (send, frames) = mpsc::sync_channel::<Arc<Vec<u8>>>(2);
        let (done, written) = mpsc::channel();
        thread::spawn(move || {
            let result = frames.into_iter().try_for_each(|frame| stdin.write_all(&frame));
            drop(stdin);
            let _ = done.send(result);
        });
        let (out, result) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = stdout.take(super::snapshot::CAPTURE_BYTES + 1).read_to_end(&mut bytes);
            let _ = out.send(read.map(|_| bytes).map_err(|e| e.to_string()));
        });
        Ok(Self { worker, send: Some(send), written, result })
    }
    pub fn push(&self, bytes: &Arc<Vec<u8>>, check: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let start = Instant::now();
        loop {
            match self.send.as_ref().unwrap().try_send(bytes.clone()) {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Full(_)) if start.elapsed() < PUSH_TIMEOUT => {
                    check()?;
                    thread::sleep(Duration::from_millis(10));
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    if let Ok(Ok(ref out)) = self.result.try_recv() {
                        check_mp4_size(out)?;
                    }
                    return Err("video encoder stalled or unavailable (check H.264 encoder support)".into());
                }
                Err(mpsc::TrySendError::Full(_)) => return Err("video encoder stalled or unavailable (check H.264 encoder support)".into()),
            }
        }
    }
    pub fn finish(mut self, expected: u64, check: &mut dyn FnMut() -> Result<(), String>) -> Result<Vec<u8>, String> {
        self.send.take();
        let start = Instant::now();
        let status = loop {
            check()?;
            if let Some(status) = self.worker.0.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if start.elapsed() > Duration::from_secs(3) {
                return Err("video encoder did not finish".into());
            }
            thread::sleep(Duration::from_millis(10));
        };
        let output = self.result.recv_timeout(Duration::from_millis(500));
        let written = self.written.recv_timeout(Duration::from_millis(500));
        finalize_output(status.success(), written, output, expected)
    }
}

fn check_mp4_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > super::snapshot::CAPTURE_BYTES {
        return Err("MP4 exceeds 64 MiB. Reduce segment_seconds in media.toml".into());
    }
    Ok(())
}

fn finalize_output(
    success: bool,
    written: Result<std::io::Result<()>, mpsc::RecvTimeoutError>,
    output: Result<Result<Vec<u8>, String>, mpsc::RecvTimeoutError>,
    expected: u64,
) -> Result<Vec<u8>, String> {
    if let Ok(Ok(ref bytes)) = output {
        check_mp4_size(bytes)?;
    }
    if !success {
        return Err("video encoding failed (check input images and H.264 encoder support)".into());
    }
    written.map_err(|_| "video input writer did not finish")?.map_err(|_| "encoder closed before all video frames were written")?;
    let bytes = output.map_err(|_| "video encoder output missing")??;
    let actual = mp4_frames(&bytes).ok_or("incomplete or malformed fragmented MP4")?;
    if actual != expected {
        return Err(format!("video frame count mismatch: submitted {expected}, encoded {actual}"));
    }
    Ok(bytes)
}

// The approved encoder writes one video track in fragmented MP4 with
// 32-bit box sizes. Parse bounded slices, never search inside encoded data.
fn next_box<'a>(bytes: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let size = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let payload = bytes.get(8..size)?;
    let name = &bytes[4..8];
    *bytes = &bytes[size..];
    Some((name, payload))
}

fn fragment_frames(mut fragment: &[u8]) -> Option<u64> {
    let mut frames = 0u64;
    let mut track = false;
    while !fragment.is_empty() {
        let (name, mut data) = next_box(&mut fragment)?;
        if name != b"traf" {
            continue;
        }
        if track {
            return None;
        }
        track = true;
        while !data.is_empty() {
            let (name, body) = next_box(&mut data)?;
            if name == b"trun" {
                // FullBox version/flags, then sample_count.
                let samples = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
                frames = frames.checked_add(u64::from(samples))?;
            }
        }
    }
    (frames > 0).then_some(frames)
}

fn mp4_frames(mut bytes: &[u8]) -> Option<u64> {
    for expected in [b"ftyp", b"moov"] {
        if next_box(&mut bytes)?.0 != expected {
            return None;
        }
    }
    let mut total = 0u64;
    loop {
        match next_box(&mut bytes)? {
            (b"moof", fragment) => {
                total = total.checked_add(fragment_frames(fragment)?)?;
                let (name, data) = next_box(&mut bytes)?;
                if name != b"mdat" || data.is_empty() {
                    return None;
                }
            }
            (b"mfra", _) if bytes.is_empty() && total > 0 => return Some(total),
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_slow_encoder_cannot_block_the_input_or_hide_its_failure() {
        let (finished, wait) = mpsc::channel();
        let mut n = 0;
        let source = Source::start(None, move |_| {
            n += 1;
            if n == 100 {
                finished.send(()).unwrap();
                return Err("window changed".into());
            }
            Ok(vec![n])
        });
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        while !source.reader.as_ref().unwrap().is_finished() {
            thread::yield_now();
        }
        assert_eq!(source.poll(Duration::ZERO).err().as_deref(), Some("window changed"));
    }

    #[test]
    fn framed_camera_rejects_oversize_and_truncated_inputs() {
        for bad in [b"--boundary\r\nContent-Length: 16777217\r\n\r\n".as_slice(), b"Content-length: 10\r\n\r\nshort", b"Content-length: 0\r\n\r\n"] {
            assert!(camera_frame(&mut &bad[..]).is_err());
        }
        assert!(camera_frame(&mut &[b'x'; 257][..]).is_err());
    }

    #[test]
    fn mp4_publication_requires_a_complete_fragment_and_trailer() {
        fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
            [((body.len() + 8) as u32).to_be_bytes().as_slice(), name, body].concat()
        }
        let run = atom(b"trun", &[0, 0, 0, 0, 0, 0, 0, 5]);
        let fragment = atom(b"moof", &atom(b"traf", &run));
        let pair = [fragment, atom(b"mdat", b"trun")].concat();
        let bytes = [atom(b"ftyp", &[]), atom(b"moov", &[]), pair.clone(), pair, atom(b"mfra", &[])].concat();
        for n in 0..bytes.len() {
            assert_eq!(mp4_frames(&bytes[..n]), None);
        }
        assert_eq!(mp4_frames(&bytes), Some(10));
        assert_eq!(fragment_frames(&atom(b"traf", &atom(b"trun", &[0; 7]))), None);
        assert_eq!(fragment_frames(&[0; 8]), None);
    }

    #[test]
    fn oversize_mp4_is_reported_even_when_encoder_exits_from_closed_pipe() {
        let oversized = vec![0u8; super::super::snapshot::CAPTURE_BYTES as usize + 1];
        let err = finalize_output(false, Ok(Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))), Ok(Ok(oversized)), 10).unwrap_err();
        assert!(err.contains("64 MiB"), "{err}");
    }
}
