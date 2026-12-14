//! CPAL owns one output stream for the playback grant. Only the producer can
//! wait. The device callback never locks, allocates, reads stdin or runs policy.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{
    AtomicBool, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cpt_client::pcm::{Resampler, SAMPLE_RATE as INPUT_RATE};
const STALL: Duration = Duration::from_millis(400);

/// The host's check, called while waiting: an error (revoked, over budget) stops playback.
pub type Check<'a> = dyn FnMut() -> Result<(), String> + 'a;

fn pause() {
    std::thread::sleep(Duration::from_millis(5));
}

#[derive(Default)]
struct State {
    generation: AtomicUsize,
    finishing: AtomicBool,
    failed: AtomicBool,
    consumed: AtomicUsize,
    discarded: AtomicUsize,
    empty_transitions: AtomicUsize,
    peak_queue: AtomicUsize,
    max_latency: AtomicUsize,
    presentation_ms: AtomicUsize,
    nonzero: AtomicUsize,
}

// A reset invalidates queued frames without taking the device down. The
// callback can already have handed off one buffer to the OS when reset arrives.
type Frame = (usize, f32);

// Best-effort presentation metadata. No allocation, locking or IO on the callback.
type Level = (usize, usize, usize);
const MAX_METER_DELAY_MS: usize = 5_000;

fn clamp_meter_delay(due_ms: usize, elapsed_ms: usize) -> usize {
    due_ms.saturating_sub(elapsed_ms).min(MAX_METER_DELAY_MS)
}

struct Meter {
    stop: Arc<AtomicBool>,
    writer: Option<std::thread::JoinHandle<()>>,
}
impl Meter {
    fn start(mut input: Consumer<Level>, opened: Instant) -> Self {
        use std::io::Write;
        let stop = Arc::new(AtomicBool::new(false));
        let end = stop.clone();
        let writer = std::thread::spawn(move || loop {
            let done = end.load(Acquire);
            while let Ok((generation, due_ms, level)) = input.pop() {
                let delay_ms = clamp_meter_delay(due_ms, opened.elapsed().as_millis() as usize);
                if writeln!(std::io::stdout().lock(), "@{generation} {delay_ms} {level}").is_err() {
                    return;
                }
            }
            if done {
                return;
            }
            pause();
        });
        Self { stop, writer: Some(writer) }
    }
}
impl Drop for Meter {
    fn drop(&mut self) {
        self.stop.store(true, Release);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

struct Renderer {
    meter: Option<Producer<Level>>,
    opened: Instant,
    queue: Consumer<Frame>,
    state: Arc<State>,
    channels: usize,
    prefill: usize,
    waiting: usize,
    active: bool,
    generation: usize,
    gain: f32,
}

impl Renderer {
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], latency: Duration) {
        let generation = self.state.generation.load(Acquire);
        let mut consumed = 0;
        if generation != self.generation {
            self.active = false;
            self.waiting = 0;
            self.generation = generation;
            // Never remove frames enqueued after this reset.
            while self.queue.peek().is_ok_and(|(g, _)| *g < generation) {
                let _ = self.queue.pop();
                consumed += 1;
            }
        }
        if consumed != 0 {
            self.state.discarded.fetch_add(consumed, Relaxed);
        }
        // A single packet must not wait forever for a second packet.
        let available = self.queue.slots();
        self.state.peak_queue.fetch_max(available, Relaxed);
        self.state.max_latency.fetch_max(latency.as_millis() as usize, Relaxed);
        if !self.active && available > 0 {
            self.active = available >= self.prefill || self.waiting >= self.prefill || self.state.finishing.load(Acquire);
            self.waiting = if self.active { 0 } else { self.waiting + data.len() / self.channels };
        }
        if !self.active && consumed == 0 {
            data.fill(T::EQUILIBRIUM);
            return;
        }
        let mut peak = 0f32;
        let mut nonzero = 0;
        let mut signal = false;
        for frame in data.chunks_exact_mut(self.channels) {
            let mut value = 0.0;
            if self.active {
                // A concurrent reset may already have queued the next response.
                if self.queue.peek().is_ok_and(|(g, _)| *g == generation) {
                    if let Ok((_, sample)) = self.queue.pop() {
                        peak = peak.max(sample.abs());
                        value = sample * self.gain;
                        consumed += 1;
                        signal = true;
                        nonzero += usize::from(value != 0.0);
                    }
                } else {
                    self.active = false;
                    self.state.empty_transitions.fetch_add(1, Relaxed);
                }
            }
            frame.fill(T::from_sample(value));
        }
        if signal {
            let due = self.opened.elapsed().saturating_add(latency).as_millis().saturating_add(1);
            if let Some(meter) = &mut self.meter {
                let _ = meter.push((generation, due as usize, (peak.min(1.) * 1000.) as usize));
            }
            self.state.presentation_ms.store(due.try_into().unwrap_or(usize::MAX), Relaxed);
            self.state.nonzero.fetch_add(nonzero, Relaxed);
        }
        if consumed != 0 {
            self.state.consumed.fetch_add(consumed, Release);
        }
    }
}

#[derive(Default)]
struct Progress {
    pending: Option<(usize, Instant)>,
}

impl Progress {
    fn check(&mut self, submitted: usize, consumed: usize, now: Instant) -> Result<(), String> {
        if consumed == submitted {
            self.pending = None;
        } else if let Some((last, since)) = self.pending.filter(|(last, _)| *last == consumed) {
            if now.duration_since(since) >= STALL {
                return Err(format!("CPAL output stalled after {last} frames"));
            }
        } else {
            self.pending = Some((consumed, now));
        }
        Ok(())
    }
}

/// The outputs of the default host, its default marked.
pub fn outputs() -> Result<serde_json::Value, String> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.id().ok());
    let mut items = Vec::new();
    for device in host.output_devices().map_err(|e| format!("CPAL output inventory: {e}"))? {
        let id = device.id().map_err(|e| format!("CPAL output identifier: {e}"))?;
        let label = device.description().ok().map(|description| description.name().to_owned());
        items.push(serde_json::json!({"device_id": id.to_string(), "label": label, "default": default.as_ref() == Some(&id)}));
    }
    Ok(serde_json::json!({"backend":"cpal", "items":items}))
}

struct Stream {
    opened: Instant,
    progress: Progress,
    empty_transitions: usize,
    _stream: cpal::Stream,
    _meter: Option<Meter>,
    queue: Producer<Frame>,
    state: Arc<State>,
    rate: u32,
    submitted: usize,
    resampler: Resampler,
}

impl Stream {
    fn open(id: Option<&str>, metered: bool, generation: usize, gain: f32) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = match id {
            Some(id) => host.device_by_id(&id.parse().map_err(|_| "invalid CPAL output device id; run cpt capture-audio outputs")?),
            None => host.default_output_device(),
        }
        .ok_or("CPAL output device unavailable; run cpt capture-audio outputs")?;
        let format = device.default_output_config().map_err(|e| format!("CPAL output configuration: {e}"))?;
        let config = format.config();
        let rate = config.sample_rate;
        if !(INPUT_RATE..=384_000).contains(&rate) || config.channels == 0 {
            return Err("unsupported CPAL channel count or output rate".into());
        }
        let state = Arc::new(State::default());
        state.generation.store(generation, Release);
        let (queue, consumer) = RingBuffer::new(rate as usize * 120 / 1000);
        let opened = Instant::now();
        let (meter, reader) = if metered {
            let (writer, reader) = RingBuffer::new(16);
            (Some(writer), Some(Meter::start(reader, opened)))
        } else {
            (None, None)
        };
        let renderer = Renderer {
            meter,
            opened,
            queue: consumer,
            state: state.clone(),
            channels: config.channels.into(),
            waiting: 0,
            prefill: rate as usize * 40 / 1000,
            active: false,
            generation: 0,
            gain,
        };
        let stream = match format.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, renderer),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, renderer),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, renderer),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, renderer),
            cpal::SampleFormat::F64 => build::<f64>(&device, &config, renderer),
            other => return Err(format!("unsupported CPAL output format {other}")),
        }?;
        stream.play().map_err(|e| format!("CPAL start: {e}"))?;
        Ok(Self {
            opened,
            progress: Progress::default(),
            empty_transitions: 0,
            _stream: stream,
            _meter: reader,
            queue,
            state,
            rate,
            submitted: 0,
            resampler: Resampler::new(INPUT_RATE, rate),
        })
    }

    fn check(&mut self) -> Result<(), String> {
        if self.state.failed.load(Acquire) {
            return Err("CPAL output stream failed".into());
        }
        self.progress.check(self.submitted, self.state.consumed.load(Acquire), Instant::now())
    }
}

fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: &cpal::StreamConfig, mut renderer: Renderer) -> Result<cpal::Stream, String> {
    let state = renderer.state.clone();
    let rate = config.sample_rate;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info| {
                let ts = info.timestamp();
                let buffer = Duration::from_secs_f64((data.len() / renderer.channels) as f64 / rate as f64);
                let latency = ts.playback.duration_since(&ts.callback).unwrap_or(buffer);
                renderer.fill(data, latency.saturating_add(buffer));
            },
            move |_| state.failed.store(true, Release),
            None,
        )
        .map_err(|e| format!("CPAL open: {e}"))
}

/// One output stream for a playback grant, opened at the first PCM written.
pub struct Player<'a> {
    id: Option<&'a str>,
    metered: bool,
    generation: usize,
    gain: f32,
    stream: Option<Stream>,
}

impl<'a> Player<'a> {
    pub fn new(id: Option<&'a str>, volume: u8, metered: bool) -> Result<Self, String> {
        if volume > 100 {
            return Err("CPAL volume_percent must be between 0 and 100".into());
        }
        Ok(Self { id, metered, generation: 0, gain: volume as f32 / 100., stream: None })
    }
}

impl Player<'_> {
    /// Whether the stream still runs (no device error or stall).
    pub fn check(&mut self) -> Result<(), String> {
        self.stream.as_mut().map_or(Ok(()), Stream::check)
    }

    pub fn report(&self) -> Option<serde_json::Value> {
        let stream = self.stream.as_ref()?;
        let state = &stream.state;
        let discarded = state.discarded.load(Relaxed);
        Some(serde_json::json!({
            "backend":"cpal", "sample_rate":stream.rate,
            "volume_percent":(self.gain * 100.).round() as u8, "nonzero_frames":state.nonzero.load(Relaxed),
            "rendered_frames":stream.submitted - discarded, "discarded_frames":discarded,
            "queue_empty_transitions":state.empty_transitions.load(Relaxed),
            "max_callback_to_buffer_end_ms":state.max_latency.load(Relaxed),
            "peak_queue_frames":state.peak_queue.load(Relaxed),
            "resets":state.generation.load(Relaxed)
        }))
    }

    pub fn reset(&mut self) {
        self.generation += 1;
        if let Some(stream) = &mut self.stream {
            stream.state.generation.fetch_add(1, Release);
            stream.resampler = Resampler::new(INPUT_RATE, stream.rate);
        }
    }

    pub fn write(&mut self, pcm: &[u8], check: &mut Check<'_>) -> Result<(), String> {
        if self.stream.is_none() {
            self.stream = Some(Stream::open(self.id, self.metered, self.generation, self.gain)?);
        }
        let stream = self.stream.as_mut().ok_or("missing CPAL stream")?;
        let deadline = Instant::now() + STALL;
        let needed = (pcm.len() / 2 * stream.rate as usize).div_ceil(INPUT_RATE as usize);
        while stream.queue.slots() < needed {
            check()?;
            stream.check()?;
            if Instant::now() >= deadline {
                return Err("CPAL stopped accepting PCM".into());
            }
            pause();
        }
        check()?;
        stream.check()?;
        let generation = stream.state.generation.load(Acquire);
        let transitions = stream.state.empty_transitions.load(Acquire);
        if transitions != stream.empty_transitions {
            // Keep the fractional clock, but never interpolate across silence.
            stream.resampler.gap();
            stream.empty_transitions = transitions;
        }
        stream.resampler.pcm16(pcm, 1.0, |sample| {
            // Space for the whole packet was reserved above, and there is one producer.
            stream.queue.push((generation, sample)).expect("reserved space");
            stream.submitted += 1;
        });
        Ok(())
    }

    pub fn finish(&mut self, check: &mut Check<'_>) -> Result<(), String> {
        let Some(stream) = &mut self.stream else { return Ok(()) };
        stream.state.finishing.store(true, Release);
        let deadline = Instant::now() + STALL;
        while stream.state.consumed.load(Acquire) < stream.submitted {
            check()?;
            stream.check()?;
            if Instant::now() >= deadline {
                return Err("CPAL playback did not drain".into());
            }
            pause();
        }
        // Callback completion precedes playback. Allow the last device buffer
        // to reach its predicted presentation time, still checking revocation.
        let due = Duration::from_millis(stream.state.presentation_ms.load(Relaxed) as u64);
        while stream.opened.elapsed() < due {
            check()?;
            stream.check()?;
            pause();
        }
        stream.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_preserves_native_samples_and_interpolation_endpoint() {
        let pcm: Vec<_> = [i16::MIN, 0, i16::MAX].into_iter().flat_map(i16::to_le_bytes).collect();
        let mut samples = Vec::new();
        Resampler::new(INPUT_RATE, INPUT_RATE).pcm16(&pcm, 1., |v| samples.push(v));
        assert_eq!(samples, [-1., 0., 32767. / 32768.]);
        samples.clear();
        Resampler::new(INPUT_RATE, INPUT_RATE * 2).pcm16(&pcm[..4], 1., |v| samples.push(v));
        assert_eq!(samples, [-1., -1., -0.5, 0.]);
    }

    #[test]
    fn watchdog_only_times_out_pending_frames_without_progress() {
        let mut progress = Progress::default();
        let t = Instant::now();
        progress.check(2, 0, t).unwrap();
        progress.check(2, 1, t + STALL).unwrap();
        progress.check(2, 2, t + 2 * STALL).unwrap();
        progress.check(2, 2, t + 100 * STALL).unwrap();
        progress.check(3, 2, t + 101 * STALL).unwrap();
        assert!(progress.check(4, 2, t + 102 * STALL).is_err());
    }

    #[test]
    fn resampling_is_packet_independent_and_applies_gain() {
        let input: Vec<_> = (0_i16..16000).flat_map(i16::to_le_bytes).collect();
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let mut converter = Resampler::new(INPUT_RATE, rate);
            let mut samples = Vec::new();
            for part in input.chunks(114) {
                converter.pcm16(part, 0.5, |v| samples.push(v));
            }
            let mut full = Vec::new();
            Resampler::new(INPUT_RATE, rate).pcm16(&input, 0.5, |v| full.push(v));
            assert_eq!(samples.len(), rate as usize);
            assert_eq!(samples, full);
            assert!((samples.last().unwrap() - 0.244).abs() < 0.001);
        }
    }

    fn renderer() -> (Producer<Frame>, Renderer) {
        let (tx, queue) = RingBuffer::new(64);
        (
            tx,
            Renderer {
                meter: None,
                opened: Instant::now(),
                queue,
                state: Arc::default(),
                channels: 2,
                prefill: 2,
                waiting: 0,
                active: false,
                generation: 0,
                gain: 1.0,
            },
        )
    }

    #[test]
    fn the_meter_reflects_signal_level_independent_of_output_gain() {
        for (gain, expected_out) in [(0.1_f32, 0.05_f32), (0.0_f32, 0.0_f32)] {
            let (mut tx, mut r) = renderer();
            let (meter, mut levels) = RingBuffer::new(4);
            r.meter = Some(meter);
            r.gain = gain;
            let mut out = [0f32; 4];
            tx.push((0, 0.5)).unwrap();
            tx.push((0, -0.5)).unwrap();
            r.fill(&mut out, Duration::from_millis(10));
            let (_, _, level) = levels.pop().unwrap();
            assert_eq!(level, 500);
            assert!((out[0] - expected_out).abs() < 1e-6);
            assert!((out[2] + expected_out).abs() < 1e-6);
        }
    }

    #[test]
    fn clamp_meter_delay_bounds_large_latency_spikes() {
        assert_eq!(clamp_meter_delay(12_000, 1_000), MAX_METER_DELAY_MS);
        assert_eq!(clamp_meter_delay(500, 1_000), 0);
        assert_eq!(clamp_meter_delay(1_250, 1_000), 250);
    }

    #[test]
    fn the_meter_only_reports_samples_sent_to_the_device() {
        let (mut tx, mut r) = renderer();
        let (meter, mut levels) = RingBuffer::new(4);
        r.meter = Some(meter);
        let mut out = [0f32; 4];
        tx.push((0, 1.)).unwrap();
        r.state.generation.store(1, Release);
        tx.push((1, 0.3)).unwrap();
        tx.push((1, -0.5)).unwrap();
        r.fill(&mut out, Duration::from_millis(10));
        let (generation, due, level) = levels.pop().unwrap();
        assert_eq!((generation, level), (1, 500));
        assert!(due >= 10);
        r.fill(&mut out, Duration::ZERO);
        assert!(levels.pop().is_err());
    }

    #[test]
    fn repeated_audio_survives_long_idle_and_reset_discards_only_old_frames() {
        let (mut tx, mut render) = renderer();
        let mut out = [1.0_f32; 4];
        for _ in 0..3 {
            for _ in 0..1000 {
                render.fill(&mut out, Duration::ZERO);
                assert_eq!(out, [0.; 4]);
            }
            tx.push((0, 0.25)).unwrap();
            tx.push((0, -0.5)).unwrap();
            render.fill(&mut out, Duration::ZERO);
            assert_eq!(out, [0.25, 0.25, -0.5, -0.5]);
        }
        tx.push((0, 1.)).unwrap();
        render.state.generation.store(1, Release);
        tx.push((1, -0.25)).unwrap();
        tx.push((1, 0.5)).unwrap();
        render.fill(&mut out, Duration::ZERO);
        assert_eq!(out, [-0.25, -0.25, 0.5, 0.5]);
        assert_eq!(render.state.consumed.load(Acquire), 9);
        assert_eq!(render.state.discarded.load(Acquire), 1);
        assert_eq!(render.state.nonzero.load(Acquire), 8);
        assert_eq!(render.state.empty_transitions.load(Acquire), 2);
    }

    #[test]
    fn short_packet_is_played_even_below_prefill_and_finish_drains_immediately() {
        for finishing in [false, true] {
            let (mut tx, mut render) = renderer();
            let mut out = [0u16; 4];
            tx.push((0, 0.5)).unwrap();
            render.state.finishing.store(finishing, Release);
            render.fill(&mut out, Duration::ZERO);
            if !finishing {
                assert_eq!(out, [32768; 4]);
                render.fill(&mut out, Duration::ZERO);
            }
            assert_eq!(out, [49152, 49152, 32768, 32768]);
        }
    }
}
