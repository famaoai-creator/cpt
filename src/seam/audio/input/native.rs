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
        atomic::{AtomicBool, Ordering},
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
    failed: Arc<AtomicBool>,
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

fn build<T: SizedSample>(device: &cpal::Device, config: &cpal::StreamConfig, mut encoder: Encoder, failed: Arc<AtomicBool>) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let error = failed.clone();
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if !encoder.encode(data) {
                    failed.store(true, Ordering::Release);
                }
            },
            move |_| error.store(true, Ordering::Release),
            None,
        )
        .map_err(|e| format!("CPAL input open: {e}"))
}

impl Source {
    fn open(input: &Input) -> Result<Self, String> {
        let id = input.uid.as_deref().ok_or("CPAL input requires a UID")?.parse().map_err(|_| "invalid CPAL input UID")?;
        let device = cpal::default_host().device_by_id(&id).ok_or("selected CPAL input unavailable")?;
        let format = device.default_input_config().map_err(|e| format!("CPAL input configuration: {e}"))?;
        let config = format.config();
        if config.channels == 0 || !(8000..=384000).contains(&config.sample_rate) {
            return Err("unsupported CPAL input format".into());
        }
        let (tx, samples) = RingBuffer::new(FRAME_SAMPLES * 12);
        let failed = Arc::new(AtomicBool::new(false));
        let encoder = Encoder { channels: config.channels.into(), rate: Resampler::new(config.sample_rate, SAMPLE_RATE), samples: tx };
        let stream = match format.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, encoder, failed.clone()),
            cpal::SampleFormat::F64 => build::<f64>(&device, &config, encoder, failed.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, encoder, failed.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, encoder, failed.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, encoder, failed.clone()),
            other => return Err(format!("unsupported CPAL input format {other}")),
        }?;
        Ok(Self { stream, samples, failed })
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

pub(super) fn stream(first: &Input, second: Option<&Input>, seconds: u32, mut authorize: impl FnMut() -> Result<(), String>) -> Result<usize, String> {
    let (tx, done) = writer()?;
    let mut sources = Vec::new();
    for input in std::iter::once(first).chain(second) {
        authorize()?;
        sources.push(Source::open(input)?);
    }
    for source in &sources {
        authorize()?;
        source.stream.play().map_err(|e| format!("CPAL input start: {e}"))?;
    }
    let deadline = Instant::now() + Duration::from_secs(u64::from(seconds) + 1);
    let mut check_at = Instant::now();
    let mut check = |progress: Instant| {
        let now = Instant::now();
        if now >= deadline || now.duration_since(progress) > Duration::from_secs(1) {
            return Err("CPAL input or consumer stalled".to_string());
        }
        if now >= check_at {
            authorize()?;
            check_at = now + Duration::from_millis(100);
        }
        Ok(())
    };
    let frames = seconds as usize * SAMPLE_RATE as usize;
    for _ in 0..frames / FRAME_SAMPLES {
        let start = Instant::now();
        loop {
            check(start)?;
            if sources.iter().any(|s| s.failed.load(Ordering::Acquire)) {
                return Err("CPAL input failed or queue overflowed".into());
            }
            if sources.iter().all(|s| s.samples.slots() >= FRAME_SAMPLES) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut packet = Vec::with_capacity(sources.len() * FRAME_SAMPLES * 2);
        for _ in 0..FRAME_SAMPLES {
            for source in &mut sources {
                packet.extend_from_slice(&source.samples.pop().map_err(|_| "CPAL input underflow")?.to_le_bytes());
            }
        }
        check(start)?;
        tx.try_send(packet).map_err(|_| "CPAL output pipe closed")?;
        loop {
            match done.recv_timeout(Duration::from_millis(20)) {
                Ok(result) => {
                    result.map_err(|e| e.to_string())?;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => check(start)?,
                Err(_) => return Err("CPAL output pipe closed".into()),
            }
        }
    }
    drop(sources);
    authorize()?;
    Ok(frames)
}
#[cfg(test)]
mod tests {
    use super::*;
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
