use super::Input;
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SizedSample,
};
use cpt_client::pcm::{Resampler, FRAME_SAMPLES, SAMPLE_RATE};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    io::{IsTerminal, Write},
    sync::{
        atomic::{AtomicIsize, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

pub(super) fn inputs() -> Result<Vec<Input>, String> {
    cpal::default_host()
        .input_devices()
        .map_err(|e| format!("CPAL input inventory: {e}"))?
        .enumerate()
        .map(|(i, d)| {
            let uid = d.id().map_err(|e| format!("CPAL input id: {e}"))?.to_string();
            let label = d.description().map(|v| v.name().to_owned()).unwrap_or_else(|_| format!("Input {}", i + 1));
            Ok(Input { uid: Some(uid), label, index: i as u32 })
        })
        .collect()
}

struct Source {
    stream: cpal::Stream,
    samples: Consumer<i16>,
    monitor: Arc<Monitor>,
    peak: u16,
    skipped: usize,
    adjusted: usize,
}
struct Monitor {
    origin: Instant,
    first_us: AtomicUsize,
    lead: AtomicIsize,
    max_latency_us: AtomicUsize,
    high_water: AtomicUsize,
    failed: AtomicUsize,
}
const CAPACITY: usize = FRAME_SAMPLES * 12;
const DEVICE_ERROR: usize = 1;
const OVERFLOW: usize = 2;

// Device timestamps may have different epochs. Only compare offsets from
// the process-wide monotonic origin after subtracting each callback latency.
fn alignment(a: usize, b: usize) -> Result<(usize, usize), String> {
    let trim = (a.abs_diff(b) as u64 * SAMPLE_RATE as u64 / 1_000_000) as usize;
    if trim >= CAPACITY {
        return Err("CPAL input start skew exceeds buffer".into());
    }
    Ok((usize::from(a > b), trim))
}

#[derive(Default)]
struct Drift {
    skew: f64,
}
impl Drift {
    // Compare clock errors, not buffer occupancy. Device periods can differ.
    fn correction(&mut self, leads: [isize; 2], available: [usize; 2]) -> Option<usize> {
        self.skew += ((leads[0] - leads[1]) as f64 - self.skew) / 50.;
        let index = usize::from(self.skew < 0.);
        if self.skew.abs() > 32. && available[index] > FRAME_SAMPLES {
            self.skew -= self.skew.signum();
            return Some(index);
        }
        None
    }
}

// Both measurements refer to the first sample of the current callback.
// Convert native sample counts only after accumulation to avoid rounding drift.
fn clock_lead(count: u64, rate: u32, elapsed: Duration) -> isize {
    let expected = elapsed.as_micros() as u64 * SAMPLE_RATE as u64 / 1_000_000;
    (count * SAMPLE_RATE as u64 / u64::from(rate)) as isize - expected as isize
}

fn capture_complete(elapsed: Duration, seconds: u32, frames: usize) -> bool {
    frames >= seconds as usize * SAMPLE_RATE as usize || (frames > 0 && elapsed >= Duration::from_secs(seconds.into()))
}

struct Encoder {
    channels: usize,
    rate: Resampler,
    samples: Producer<i16>,
}

impl Encoder {
    fn encode<T: SizedSample>(&mut self, data: &[T]) -> bool
    where
        f32: FromSample<T>,
    {
        let mut ok = true;
        for frame in data.chunks_exact(self.channels) {
            let mono = frame.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / self.channels as f32;
            self.rate.push(mono, |sample| {
                ok &= self.samples.push((sample * 32768.).round() as i16).is_ok();
            });
            if !ok {
                break;
            }
        }
        ok
    }
}

fn build<T: SizedSample>(device: &cpal::Device, config: &cpal::StreamConfig, mut encoder: Encoder, monitor: Arc<Monitor>) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let error = monitor.clone();
    let mut count = 0u64;
    let mut first = None;
    let rate = config.sample_rate;
    device
        .build_input_stream(
            config,
            move |data: &[T], info| {
                if data.is_empty() {
                    return;
                }
                let ts = info.timestamp();
                let latency = ts.callback.duration_since(&ts.capture).unwrap_or_default();
                monitor.max_latency_us.fetch_max(latency.as_micros() as usize, Ordering::Relaxed);
                let capture = monitor.origin.elapsed().saturating_sub(latency);
                let start = *first.get_or_insert_with(|| {
                    monitor.first_us.store(capture.as_micros() as usize + 1, Ordering::Release);
                    capture
                });
                monitor.lead.store(clock_lead(count, rate, capture.saturating_sub(start)), Ordering::Relaxed);
                count += (data.len() / encoder.channels) as u64;
                if !encoder.encode(data) {
                    monitor.failed.store(OVERFLOW, Ordering::Release);
                } else {
                    monitor.high_water.fetch_max(CAPACITY - encoder.samples.slots(), Ordering::Relaxed);
                }
            },
            move |_| error.failed.store(DEVICE_ERROR, Ordering::Release),
            None,
        )
        .map_err(|e| format!("CPAL input open: {e}"))
}

impl Source {
    fn open(input: &Input, origin: Instant) -> Result<Self, String> {
        let id = input.uid.as_deref().ok_or("CPAL input requires a UID")?.parse().map_err(|_| "invalid CPAL input UID")?;
        let device = cpal::default_host().device_by_id(&id).ok_or("selected CPAL input unavailable")?;
        let format = device.default_input_config().map_err(|e| format!("CPAL input configuration: {e}"))?;
        let config = format.config();
        if config.channels == 0 || !(8000..=384000).contains(&config.sample_rate) {
            return Err("unsupported CPAL input format".into());
        }
        let (tx, samples) = RingBuffer::new(CAPACITY);
        let monitor = Arc::new(Monitor { origin, first_us: 0.into(), lead: 0.into(), max_latency_us: 0.into(), high_water: 0.into(), failed: 0.into() });
        let encoder = Encoder { channels: config.channels.into(), rate: Resampler::new(config.sample_rate, SAMPLE_RATE), samples: tx };
        let stream = match format.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, encoder, monitor.clone()),
            cpal::SampleFormat::F64 => build::<f64>(&device, &config, encoder, monitor.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, encoder, monitor.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, encoder, monitor.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, encoder, monitor.clone()),
            other => return Err(format!("unsupported CPAL input format {other}")),
        }?;
        Ok(Self { stream, samples, monitor, peak: 0, skipped: 0, adjusted: 0 })
    }

    fn packet(&mut self, compress: bool) -> Result<[i16; FRAME_SAMPLES], String> {
        let mut pop = || self.samples.pop().map_err(|_| "CPAL input underflow");
        let mut previous = if compress {
            self.adjusted += 1;
            pop()?
        } else {
            0
        };
        let mut frame = [0; FRAME_SAMPLES];
        for (i, sample) in frame.iter_mut().enumerate() {
            let next = pop()?;
            *sample = if compress {
                let weight = i as f32 / (FRAME_SAMPLES - 1) as f32;
                (previous as f32 * (1. - weight) + next as f32 * weight).round() as i16
            } else {
                next
            };
            previous = next;
            self.peak = self.peak.max(sample.unsigned_abs());
        }
        Ok(frame)
    }
}

// Keep a slow downstream reader from blocking revocation. The writer owns
// only a duplicate pipe handle and at most one packet. Never queue a second
// packet until the previous write is acknowledged.
type Pipe = (mpsc::SyncSender<Vec<u8>>, mpsc::Receiver<std::io::Result<()>>);
fn writer() -> Result<Pipe, String> {
    let out = std::io::stdout();
    if out.is_terminal() {
        return Err("PCM stream requires redirected stdout".into());
    }
    #[cfg(unix)]
    let handle = {
        use std::os::fd::AsFd;
        out.as_fd().try_clone_to_owned()
    };
    #[cfg(windows)]
    let handle = {
        use std::os::windows::io::AsHandle;
        out.as_handle().try_clone_to_owned()
    };
    let mut pipe = std::fs::File::from(handle.map_err(|e| e.to_string())?);
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
    let (ack, done) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            for packet in rx {
                if ack.send(pipe.write_all(&packet)).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((tx, done))
}

pub(super) fn stream(
    first: &Input,
    second: Option<&Input>,
    seconds: u32,
    probe: bool,
    mut authorize: impl FnMut() -> Result<(), String>,
) -> Result<(usize, serde_json::Value), String> {
    let pipe = if probe { None } else { Some(writer()?) };
    let origin = Instant::now();
    let mut aligned = second.is_none();
    let mut drift = Drift::default();
    let mut sources = Vec::new();
    for input in std::iter::once(first).chain(second) {
        authorize()?;
        sources.push(Source::open(input, origin)?);
    }
    for source in &sources {
        authorize()?;
        source.stream.play().map_err(|e| format!("CPAL input start: {e}"))?;
    }
    let started = Instant::now();
    let mut check_at = Instant::now();
    let mut check = |progress: Instant, stall: &str| {
        let now = Instant::now();
        if now.duration_since(progress) > Duration::from_secs(1) {
            return Err(stall.to_string());
        }
        if now >= check_at {
            authorize()?;
            check_at = now + Duration::from_millis(100);
        }
        Ok(())
    };
    let mut delivered = 0;
    'capture: loop {
        let start = Instant::now();
        loop {
            check(start, "CPAL input stalled")?;
            for source in &sources {
                match source.monitor.failed.load(Ordering::Acquire) {
                    DEVICE_ERROR => return Err("CPAL input device failed".into()),
                    OVERFLOW => return Err("CPAL input queue overflow".into()),
                    _ => {}
                }
            }
            // A probe requests exactly one second of samples. Live capture
            // also reserves the grant tail even on a slow hardware clock.
            if capture_complete(if probe { Duration::ZERO } else { started.elapsed() }, seconds, delivered) {
                break 'capture;
            }
            if !aligned {
                let first = sources[0].monitor.first_us.load(Ordering::Acquire);
                let second = sources[1].monitor.first_us.load(Ordering::Acquire);
                if first != 0 && second != 0 {
                    let (earlier, trim) = alignment(first, second)?;
                    let source = &mut sources[earlier];
                    while source.skipped < trim && source.samples.pop().is_ok() {
                        source.skipped += 1;
                    }
                    aligned = source.skipped == trim;
                }
            }
            if aligned && sources.iter().all(|s| s.samples.slots() >= FRAME_SAMPLES) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let correction = if sources.len() == 2 {
            let lead = |s: &Source| s.monitor.lead.load(Ordering::Relaxed) - s.adjusted as isize;
            drift.correction([lead(&sources[0]), lead(&sources[1])], [sources[0].samples.slots(), sources[1].samples.slots()])
        } else {
            None
        };
        let mut frames = [[0; FRAME_SAMPLES]; 2];
        for (i, source) in sources.iter_mut().enumerate() {
            frames[i] = source.packet(correction == Some(i))?;
        }
        delivered += FRAME_SAMPLES;
        let Some((tx, done)) = &pipe else { continue };
        let mut packet = Vec::with_capacity(sources.len() * FRAME_SAMPLES * 2);
        for i in 0..FRAME_SAMPLES {
            for frame in &frames[..sources.len()] {
                packet.extend_from_slice(&frame[i].to_le_bytes());
            }
        }
        check(start, "CPAL input stalled")?;
        tx.try_send(packet).map_err(|_| "CPAL output pipe closed")?;
        loop {
            match done.recv_timeout(Duration::from_millis(20)) {
                Ok(result) => {
                    result.map_err(|e| e.to_string())?;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => check(start, "CPAL output consumer stalled")?,
                Err(_) => return Err("CPAL output pipe closed".into()),
            }
        }
    }
    let tracks: Vec<_> = sources
        .iter()
        .map(|s| {
            serde_json::json!({
                "peak_pcm":s.peak,"peak_queue_samples":s.monitor.high_water.load(Ordering::Relaxed),
                "max_capture_to_callback_us":s.monitor.max_latency_us.load(Ordering::Relaxed),
                "alignment_samples":s.skipped,"drift_samples":s.adjusted
            })
        })
        .collect();
    drop(sources);
    authorize()?;
    Ok((delivered, serde_json::json!({"backend":"cpal","tracks":tracks,"sample_rate":SAMPLE_RATE})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn align_earlier_track_only() {
        assert_eq!(alignment(100, 10100).unwrap(), (0, 160));
        assert_eq!(alignment(10100, 100).unwrap(), (1, 160));
        assert!(alignment(1, 240001).is_err());
    }
    #[test]
    fn healthy_slow_clock_ends_at_wall_budget() {
        let seconds = 43200;
        let frames = seconds as usize * 16000;
        let slow = frames - frames / 10000;
        assert!(capture_complete(Duration::from_secs(seconds as u64), seconds, slow));
        assert!(!capture_complete(Duration::from_secs(seconds as u64 - 1), seconds, slow));
        assert!(capture_complete(Duration::from_secs(seconds as u64 - 1), seconds, frames));
    }
    #[test]
    fn different_callback_sizes_at_equal_rate_need_no_correction() {
        let mut drift = Drift::default();
        for i in 0..30000u64 {
            let lead = |period| {
                let count = i * 960 / period * period;
                clock_lead(count, 48000, Duration::from_micros(count * 1_000_000 / 48000))
            };
            assert_eq!(drift.correction([lead(128), lead(1024)], [350, 850]), None);
        }
    }
    #[test]
    fn bounded_skew_over_ten_minutes() {
        for sign in [-1, 1] {
            let mut drift = Drift::default();
            let mut skew: i32 = 0;
            for frame in 0..30000 {
                if frame % 6 == 0 {
                    skew += sign;
                }
                let jitter = if frame % 2 == 0 { 16 } else { -16 };
                if let Some(i) = drift.correction([(skew + jitter) as isize, 0], [512, 1024]) {
                    skew += if i == 0 { -1 } else { 1 };
                }
                assert!(skew.abs() < 64);
            }
        }
    }
    #[test]
    fn downmix_resample_and_bound_backlog() {
        let (samples, mut rx) = RingBuffer::new(FRAME_SAMPLES);
        let mut encoder = Encoder { channels: 2, rate: Resampler::new(48000, SAMPLE_RATE), samples };
        for _ in 0..3 {
            assert!(encoder.encode(&[0.5f32, 0.0].repeat(320)));
        }
        assert!(!encoder.encode(&[0i16; 6]));
        for _ in 0..FRAME_SAMPLES {
            assert_eq!(rx.pop().unwrap(), 8192);
        }
        assert!(rx.pop().is_err());
    }
}
