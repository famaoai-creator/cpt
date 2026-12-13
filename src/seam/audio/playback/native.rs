//! CPAL owns one output stream for the playback grant. Only the producer can
//! wait. The device callback never locks, allocates, reads stdin or runs policy.
use super::{pause, Check, Duration, Instant, Output};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{
    AtomicBool, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::Arc;

const INPUT_RATE: u32 = 16_000;
const STALL: Duration = Duration::from_millis(400);

#[derive(Default)]
struct State {
    generation: AtomicUsize,
    finishing: AtomicBool,
    failed: AtomicBool,
    consumed: AtomicUsize,
    discarded: AtomicUsize,
    empty_transitions: AtomicUsize,
    tail_ms: AtomicUsize,
}

// A reset invalidates queued frames without taking the device down. The
// callback can already have handed off one buffer to the OS when reset arrives.
type Frame = (usize, f32);

struct Renderer {
    queue: Consumer<Frame>,
    state: Arc<State>,
    channels: usize,
    prefill: usize,
    waiting: usize,
    active: bool,
    generation: usize,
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
        if !self.active && available > 0 {
            self.active = available >= self.prefill || self.waiting >= self.prefill || self.state.finishing.load(Acquire);
            self.waiting = if self.active { 0 } else { self.waiting + data.len() / self.channels };
        }
        let mut signal = false;
        for frame in data.chunks_exact_mut(self.channels) {
            let mut value = 0.0;
            if self.active {
                // A concurrent reset may already have queued the next response.
                if self.queue.peek().is_ok_and(|(g, _)| *g == generation) {
                    if let Ok((_, sample)) = self.queue.pop() {
                        value = sample;
                        consumed += 1;
                        signal = true;
                    }
                } else {
                    self.active = false;
                    self.state.empty_transitions.fetch_add(1, Relaxed);
                }
            }
            frame.fill(T::from_sample(value));
        }
        if signal {
            self.state.tail_ms.store(latency.as_millis() as usize + 1, Relaxed);
        }
        if consumed != 0 {
            self.state.consumed.fetch_add(consumed, Release);
        }
    }
}

// Linear interpolation on the producer side. Keep the fractional position
// across packets (in particular 16 kHz -> 44.1 kHz), including short packets.
#[derive(Default)]
struct Resampler {
    phase: u32,
    previous: Option<f32>,
}

impl Resampler {
    fn convert(&mut self, pcm: &[u8], rate: u32, gain: f32, mut emit: impl FnMut(f32)) {
        for pair in pcm.as_chunks::<2>().0 {
            let value = i16::from_le_bytes(*pair) as f32 * gain / 32768.;
            let prev = self.previous.replace(value).unwrap_or(value);
            while self.phase < rate {
                emit(prev + (value - prev) * (self.phase as f32 / rate as f32));
                self.phase += INPUT_RATE;
            }
            self.phase -= rate;
        }
    }
}

struct Stream {
    _stream: cpal::Stream,
    queue: Producer<Frame>,
    state: Arc<State>,
    rate: u32,
    submitted: usize,
    resampler: Resampler,
}

impl Stream {
    fn open(id: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = match id {
            Some(id) => host.device_by_id(&id.parse().map_err(|_| "invalid CPAL output device id")?),
            None => host.default_output_device(),
        }
        .ok_or("CPAL output device unavailable")?;
        let format = device.default_output_config().map_err(|e| format!("CPAL output configuration: {e}"))?;
        let config = format.config();
        let rate = config.sample_rate;
        if !(INPUT_RATE..=384_000).contains(&rate) || config.channels == 0 {
            return Err("unsupported CPAL channel count or output rate".into());
        }
        let state = Arc::new(State::default());
        let (queue, consumer) = RingBuffer::new(rate as usize * 120 / 1000);
        let renderer = Renderer {
            queue: consumer,
            state: state.clone(),
            channels: config.channels.into(),
            waiting: 0,
            prefill: rate as usize * 40 / 1000,
            active: false,
            generation: 0,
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
        Ok(Self { _stream: stream, queue, state, rate, submitted: 0, resampler: Resampler::default() })
    }

    fn check(&self) -> Result<(), String> {
        if self.state.failed.load(Acquire) {
            return Err("CPAL output stream failed".into());
        }
        Ok(())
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

pub(super) struct Player<'a> {
    id: Option<&'a str>,
    gain: f32,
    stream: Option<Stream>,
}

impl<'a> Player<'a> {
    pub(super) fn new(id: Option<&'a str>, volume: u8) -> Result<Self, String> {
        if volume > 100 {
            return Err("CPAL volume_percent must be between 0 and 100".into());
        }
        Ok(Self { id, gain: volume as f32 / 100., stream: None })
    }
}

impl Output for Player<'_> {
    fn check(&mut self) -> Result<(), String> {
        self.stream.as_ref().map_or(Ok(()), Stream::check)
    }

    fn report(&self) -> Option<serde_json::Value> {
        let stream = self.stream.as_ref()?;
        let state = &stream.state;
        let discarded = state.discarded.load(Relaxed);
        Some(serde_json::json!({
            "backend":"cpal", "sample_rate":stream.rate,
            "rendered_frames":stream.submitted - discarded, "discarded_frames":discarded,
            "queue_empty_transitions":state.empty_transitions.load(Relaxed),
            "resets":state.generation.load(Relaxed)
        }))
    }

    fn reset(&mut self) {
        if let Some(stream) = &mut self.stream {
            stream.state.generation.fetch_add(1, Release);
            stream.resampler = Resampler::default();
        }
    }

    fn write(&mut self, pcm: &[u8], check: &mut Check<'_>) -> Result<(), String> {
        if self.stream.is_none() {
            self.stream = Some(Stream::open(self.id)?);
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
        stream.resampler.convert(pcm, stream.rate, self.gain, |sample| {
            // Space for the whole packet was reserved above, and there is one producer.
            stream.queue.push((generation, sample)).expect("reserved space");
            stream.submitted += 1;
        });
        Ok(())
    }

    fn finish(&mut self, check: &mut Check<'_>) -> Result<(), String> {
        let Some(stream) = &self.stream else { return Ok(()) };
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
        let tail = Duration::from_millis(stream.state.tail_ms.load(Relaxed) as u64);
        let start = Instant::now();
        while start.elapsed() < tail {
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
    fn resampling_is_packet_independent_and_applies_gain() {
        let input: Vec<_> = (0_i16..16000).flat_map(i16::to_le_bytes).collect();
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let mut converter = Resampler::default();
            let mut samples = Vec::new();
            for part in input.chunks(114) {
                converter.convert(part, rate, 0.5, |v| samples.push(v));
            }
            let mut full = Vec::new();
            Resampler::default().convert(&input, rate, 0.5, |v| full.push(v));
            assert_eq!(samples.len(), rate as usize);
            assert_eq!(samples, full);
            assert!((samples.last().unwrap() - 0.244).abs() < 0.001);
        }
    }

    fn renderer() -> (Producer<Frame>, Renderer) {
        let (tx, queue) = RingBuffer::new(64);
        (tx, Renderer { queue, state: Arc::default(), channels: 2, prefill: 2, waiting: 0, active: false, generation: 0 })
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
