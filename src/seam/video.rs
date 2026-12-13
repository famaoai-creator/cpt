//! Frame sources and a bounded, silent MP4 sink. No event policy or file destinations.
use super::media::{named, CaptureDevices, Input};
use cpt_adapter::driver::media::{CAMERA_VIDEO, ENCODE_VIDEO};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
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
    frames: mpsc::Receiver<Result<Frame, String>>,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let window = self.worker.take().is_none();
        if let Some(reader) = self.reader.take() {
            // Disconnect a producer waiting for the last frame to be consumed.
            self.frames = mpsc::sync_channel(1).1;
            if window || reader.is_finished() {
                let _ = reader.join();
            }
        }
    }
}
impl Source {
    fn start(worker: Option<Worker>, mut next: impl FnMut(&AtomicBool) -> Result<Vec<u8>, String> + Send + 'static) -> Self {
        let (send, frames) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let reader = thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                let frame = next(&stop).map(|bytes| Frame { received: Instant::now(), bytes: Arc::new(bytes) });
                let failed = frame.is_err();
                if send.send(frame).is_err() || failed {
                    break;
                }
            }
        });
        Self { worker, cancel, reader: Some(reader), frames }
    }
    pub fn poll(&self, wait: Duration) -> Result<Option<Frame>, String> {
        match self.frames.recv_timeout(wait) {
            Ok(frame) => frame.map(Some),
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
            due = Instant::now() + Duration::from_millis(200);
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

pub(crate) struct Encoder {
    worker: Worker,
    send: Option<mpsc::SyncSender<Arc<Vec<u8>>>>,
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
        thread::spawn(move || {
            for frame in frames {
                if stdin.write_all(&frame).is_err() {
                    break;
                }
            }
        });
        let (out, result) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = stdout.take(super::snapshot::CAPTURE_BYTES + 1).read_to_end(&mut bytes);
            let _ = out.send(read.map(|_| bytes).map_err(|e| e.to_string()));
        });
        Ok(Self { worker, send: Some(send), result })
    }
    pub fn push(&self, bytes: &Arc<Vec<u8>>, check: &dyn Fn() -> Result<(), String>) -> Result<(), String> {
        let start = Instant::now();
        loop {
            match self.send.as_ref().unwrap().try_send(bytes.clone()) {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Full(_)) if start.elapsed() < Duration::from_millis(500) => {
                    check()?;
                    thread::sleep(Duration::from_millis(10));
                }
                _ => return Err("video encoder stalled or unavailable (check libx264 support)".into()),
            }
        }
    }
    pub fn finish(mut self, check: &dyn Fn() -> Result<(), String>) -> Result<Vec<u8>, String> {
        self.send.take();
        let start = Instant::now();
        loop {
            check()?;
            if let Some(status) = self.worker.0.try_wait().map_err(|e| e.to_string())? {
                if !status.success() {
                    return Err("video encoding failed (check input images and libx264 support)".into());
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(3) {
                return Err("video encoder did not finish".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        let bytes = self.result.recv_timeout(Duration::from_millis(500)).map_err(|_| "video encoder output missing")??;
        if bytes.len() as u64 > super::snapshot::CAPTURE_BYTES || !complete_mp4(&bytes) {
            return Err("invalid or oversized MP4 segment".into());
        }
        Ok(bytes)
    }
}

fn complete_mp4(mut bytes: &[u8]) -> bool {
    let mut boxes = 0;
    while bytes.len() >= 8 {
        let n = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        if n < 8 || n > bytes.len() {
            return false;
        }
        match &bytes[4..8] {
            b"ftyp" if boxes == 0 => boxes = 1,
            b"moov" if boxes == 1 => boxes = 2,
            b"moof" if boxes == 2 || boxes == 4 => boxes = 3,
            b"mdat" if boxes == 3 && n > 8 => boxes = 4,
            b"mfra" if boxes == 4 => boxes = 5,
            _ => return false,
        }
        bytes = &bytes[n..];
    }
    bytes.is_empty() && boxes == 5
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framed_camera_rejects_oversize_and_truncated_inputs() {
        for bad in [b"--boundary\r\nContent-Length: 16777217\r\n\r\n".as_slice(), b"Content-length: 10\r\n\r\nshort", b"Content-length: 0\r\n\r\n"] {
            assert!(camera_frame(&mut &bad[..]).is_err());
        }
        assert!(camera_frame(&mut &[b'x'; 257][..]).is_err());
    }

    #[test]
    fn mp4_publication_requires_a_complete_fragment_and_trailer() {
        let mut bytes = Vec::new();
        for name in [b"ftyp", b"moov", b"moof", b"mdat", b"mfra"] {
            assert!(!complete_mp4(&bytes));
            bytes.extend_from_slice(&9u32.to_be_bytes());
            bytes.extend_from_slice(name);
            bytes.push(1);
        }
        assert!(complete_mp4(&bytes));
        bytes.pop();
        assert!(!complete_mp4(&bytes));
    }
}
