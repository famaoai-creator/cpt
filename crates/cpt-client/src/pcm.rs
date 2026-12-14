//! PCM contract for the CPT audio pipes, and the device-independent maths on it (decoding,
//! interleaving, levels, the playback meter, keeping two inputs in step, resampling). No
//! device handles or OS dependencies.
pub const SAMPLE_RATE: u32 = 16_000;
pub const FRAME_MS: u64 = 20;
pub const FRAME_SAMPLES: usize = SAMPLE_RATE as usize * FRAME_MS as usize / 1000;
pub const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
pub const PACKET_BYTES: usize = 16 + FRAME_BYTES;

// A tenth-order Butterworth low-pass, implemented as five biquads in
// increasing Q order. Compute coefficients once, outside the audio callback.
struct Section {
    b: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}
impl Section {
    fn low_pass(input: u32, output: u32, index: usize) -> Self {
        use std::f64::consts::PI;
        let k = (PI * 0.42 * f64::from(output) / f64::from(input)).tan();
        let damping = 2. * (PI * (2 * index + 1) as f64 / 20.).cos();
        let scale = 1. / (1. + k * damping + k * k);
        Self { b: k * k * scale, a1: 2. * (k * k - 1.) * scale, a2: (1. - k * damping + k * k) * scale, z1: 0., z2: 0. }
    }
    fn filter(&mut self, x: f64, start: bool) -> f64 {
        // Extend the first sample backwards at startup and after a gap.
        let y = if start { x } else { self.b * x + self.z1 };
        self.z1 = if start { (1. - self.b) * x } else { 2. * self.b * x - self.a1 * y + self.z2 };
        self.z2 = self.b * x - self.a2 * y;
        y
    }
}

/// Streaming interpolation with anti-alias filtering on downsampling.
/// Phase is retained across packets. Rates must be positive.
pub struct Resampler {
    filter: Vec<Section>,
    step: u64,
    rate: u64,
    phase: u64,
    previous: Option<f32>,
}

impl Resampler {
    pub fn new(input: u32, output: u32) -> Self {
        assert!(input != 0 && output != 0);
        let filter = if input > output { (0..5).map(|i| Section::low_pass(input, output, i)).collect() } else { Vec::new() };
        Self { filter, step: input.into(), rate: output.into(), phase: input.into(), previous: None }
    }

    /// Timestamp the first sample at zero for protocols whose clock starts
    /// with the first measured value instead of the first complete interval.
    pub fn at_zero(input: u32, output: u32) -> Self {
        Self { phase: output.into(), ..Self::new(input, output) }
    }

    /// Preserve the clock but do not interpolate across an idle period.
    pub fn gap(&mut self) {
        self.previous = None;
    }

    pub fn push(&mut self, value: f32, mut emit: impl FnMut(f32)) {
        let x = if value.is_finite() { f64::from(value) } else { 0. };
        let start = self.previous.is_none();
        let value = self.filter.iter_mut().fold(x, |x, s| s.filter(x, start)) as f32;
        let prev = self.previous.replace(value).unwrap_or(value);
        while self.phase <= self.rate {
            emit(if self.phase == self.rate { value } else { prev + (value - prev) * (self.phase as f32 / self.rate as f32) });
            self.phase += self.step;
        }
        self.phase -= self.rate;
    }

    pub fn pcm16(&mut self, pcm: &[u8], gain: f32, mut emit: impl FnMut(f32)) {
        for sample in samples(pcm) {
            self.push(sample as f32 * gain / 32768., &mut emit);
        }
    }
}

/// The 16-bit little-endian samples of `pcm`. A trailing odd byte is not a sample.
pub fn samples(pcm: &[u8]) -> impl ExactSizeIterator<Item = i16> + '_ {
    pcm.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair))
}

/// Writes `samples` as 16-bit little-endian PCM to the start of `output`: the bytes written.
/// Only as many samples as fit.
pub fn encode(samples: &[i16], output: &mut [u8]) -> usize {
    let mut written = 0;
    for (pair, sample) in output.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
        *pair = sample.to_le_bytes();
        written += 2;
    }
    written
}

/// Interleaves equally long 16-bit PCM tracks (bytes) into `output`, a sample of each track
/// in turn: the bytes written. None if the tracks differ in length, end mid-sample, or do
/// not fit.
pub fn interleave(tracks: &[&[u8]], output: &mut [u8]) -> Option<usize> {
    let Some(length) = tracks.first().map(|track| track.len()) else { return Some(0) };
    if tracks.iter().any(|track| track.len() != length) || !length.is_multiple_of(2) {
        return None;
    }
    let total = length.checked_mul(tracks.len())?;
    let output = output.get_mut(..total)?;
    for (index, frame) in output.chunks_exact_mut(2 * tracks.len()).enumerate() {
        let offset = index * 2;
        for (slot, track) in frame.as_chunks_mut::<2>().0.iter_mut().zip(tracks) {
            slot.copy_from_slice(&track[offset..offset + 2]);
        }
    }
    Some(total)
}

/// The largest magnitude among `samples` (0 for none).
pub fn peak(samples: impl IntoIterator<Item = i16>) -> u16 {
    samples.into_iter().map(i16::unsigned_abs).max().unwrap_or(0)
}

/// Whether the root mean square of `samples` reaches `level`. Compared on the sum of
/// squares, without rounding. True for no samples: a caller that needs signal checks that.
pub fn rms_reaches(samples: impl IntoIterator<Item = i16>, level: u16) -> bool {
    let (energy, count) = samples.into_iter().fold((0u64, 0u64), |(energy, count), sample| (energy + u64::from(sample.unsigned_abs()).pow(2), count + 1));
    energy >= u64::from(level).pow(2) * count
}

/// The playback level meter. A CPAL player that meters writes one line per device buffer
/// with signal, `@<generation> <delay_ms> <level>`: the level of its loudest sample, to be
/// shown after the delay (when the device plays it).
pub mod meter {
    /// The largest delay a meter line gives. A larger latency spike is shown at this.
    pub const MAX_DELAY_MS: u64 = 5_000;
    /// The level of a full-scale sample.
    pub const FULL_SCALE: u64 = 1_000;

    /// The delay until a buffer due at `due_ms` plays, `elapsed_ms` after the stream opened.
    pub fn delay(due_ms: usize, elapsed_ms: usize) -> usize {
        due_ms.saturating_sub(elapsed_ms).min(MAX_DELAY_MS as usize)
    }

    /// The level of a peak given as a float sample (full scale 1.0, larger clipped).
    pub fn level(peak: f32) -> usize {
        (peak.min(1.) * FULL_SCALE as f32) as usize
    }

    /// The level of a peak given as a 16-bit magnitude (full scale 32768).
    pub fn level_pcm16(peak: u16) -> u64 {
        u64::from(peak) * FULL_SCALE / 32768
    }

    /// A meter line without its `@`: generation, delay and level. None if it is not one or
    /// its delay or level is out of bounds.
    pub fn parse(line: &str) -> Option<(u64, u64, u64)> {
        let mut fields = line.split_ascii_whitespace();
        let mut number = || fields.next().and_then(|v| v.parse::<u64>().ok());
        let (generation, delay, level) = (number()?, number()?, number()?);
        if fields.next().is_some() || delay > MAX_DELAY_MS || level > FULL_SCALE {
            return None;
        }
        Some((generation, delay, level))
    }
}

/// Keeping two live tracks of different devices in step: where each starts, how far each
/// clock runs ahead, and when to drop a sample from one.
pub mod drift {
    use super::{FRAME_SAMPLES, SAMPLE_RATE};
    use std::time::Duration;

    /// Which of two tracks started first, and how many of its samples to drop so both
    /// start together. The starts are microseconds from one monotonic origin, after each
    /// device's capture latency (device timestamps may have different epochs). None if the
    /// skew is `limit` samples or more.
    pub fn alignment(first_us: usize, second_us: usize, limit: usize) -> Option<(usize, usize)> {
        let trim = (first_us.abs_diff(second_us) as u64 * SAMPLE_RATE as u64 / 1_000_000) as usize;
        if trim >= limit {
            return None;
        }
        Some((usize::from(first_us > second_us), trim))
    }

    /// How many samples (at cpt's rate) a device's clock is ahead of the wall clock: `count`
    /// native samples at `rate` delivered `elapsed` after its first. Both refer to the first
    /// sample of the current callback; native counts convert only after accumulation, so
    /// rounding does not drift.
    pub fn clock_lead(count: u64, rate: u32, elapsed: Duration) -> isize {
        let expected = elapsed.as_micros() as u64 * SAMPLE_RATE as u64 / 1_000_000;
        (count * SAMPLE_RATE as u64 / u64::from(rate)) as isize - expected as isize
    }

    /// The smoothed skew between two tracks' clock leads.
    #[derive(Default)]
    pub struct Drift {
        skew: f64,
    }

    impl Drift {
        /// The track that should give one sample up now, if any: the one whose clock runs
        /// ahead by more than 32 samples (smoothed), when it has more than a frame queued.
        /// Compares clock errors, not buffer occupancy: device periods can differ.
        pub fn correction(&mut self, leads: [isize; 2], available: [usize; 2]) -> Option<usize> {
            self.skew += ((leads[0] - leads[1]) as f64 - self.skew) / 50.;
            let index = usize::from(self.skew < 0.);
            if self.skew.abs() > 32. && available[index] > FRAME_SAMPLES {
                self.skew -= self.skew.signum();
                return Some(index);
            }
            None
        }
    }

    /// Squeezes `input` into `output`, one sample shorter, by linear interpolation: the
    /// first and last samples are kept. `input` must be one longer than `output`, which
    /// holds at least two samples.
    pub fn squeeze(input: &[i16], output: &mut [i16]) {
        assert!(output.len() >= 2 && input.len() == output.len() + 1);
        let last = (output.len() - 1) as f32;
        for (i, (sample, pair)) in output.iter_mut().zip(input.windows(2)).enumerate() {
            let weight = i as f32 / last;
            *sample = (pair[0] as f32 * (1. - weight) + pair[1] as f32 * weight).round() as i16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn samples_round_trip_little_endian_and_ignore_a_trailing_byte() {
        let pcm = [0x00, 0x80, 0xff, 0x7f, 0x01, 0x00, 0x09];
        assert_eq!(samples(&pcm).collect::<Vec<_>>(), [i16::MIN, i16::MAX, 1]);
        let mut out = [0xaa; 7];
        assert_eq!(encode(&[i16::MIN, i16::MAX, 1], &mut out), 6);
        assert_eq!(out, [0x00, 0x80, 0xff, 0x7f, 0x01, 0x00, 0xaa]);
        assert_eq!(encode(&[1, 2, 3], &mut out[..3]), 2, "only what fits");
    }

    #[test]
    fn interleaving_takes_a_sample_of_each_track_in_turn() {
        let mut out = [0; 8];
        assert_eq!(interleave(&[&[1, 2, 3, 4], &[5, 6, 7, 8]], &mut out), Some(8));
        assert_eq!(out, [1, 2, 5, 6, 3, 4, 7, 8]);
        assert_eq!(interleave(&[&[1, 2, 3, 4]], &mut out), Some(4), "one track is a copy");
        assert_eq!(interleave(&[], &mut out), Some(0));
        assert_eq!(interleave(&[&[1, 2], &[3, 4, 5, 6]], &mut out), None, "different lengths");
        assert_eq!(interleave(&[&[1], &[2]], &mut out), None, "mid-sample");
        assert_eq!(interleave(&[&[1, 2, 3, 4], &[5, 6, 7, 8]], &mut out[..7]), None, "does not fit");
    }

    #[test]
    fn peak_and_rms_compare_without_rounding() {
        assert_eq!(peak([3, i16::MIN, 7]), 32768);
        assert_eq!(peak([]), 0);
        assert!(rms_reaches([-200; 320], 200) && !rms_reaches([-199; 320], 200));
        // A click has a high peak but little energy.
        let mut click = [0; 320];
        click[0] = 20_000;
        assert!(peak(click) >= 1000 && !rms_reaches(click, 1200));
        assert!(rms_reaches([], 1), "no samples: the caller decides");
    }

    #[test]
    fn meter_lines_are_bounded_on_both_sides() {
        assert_eq!(meter::delay(12_000, 1_000), 5_000);
        assert_eq!(meter::delay(500, 1_000), 0);
        assert_eq!(meter::delay(1_250, 1_000), 250);
        assert_eq!((meter::level(0.5), meter::level(3.), meter::level(0.)), (500, 1000, 0));
        assert_eq!((meter::level_pcm16(16384), meter::level_pcm16(32768), meter::level_pcm16(32767)), (500, 1000, 999));
        assert_eq!(meter::parse("3 250 500\n"), Some((3, 250, 500)));
        for bad in ["3 5001 1", "3 1 1001", "3 1", "3 1 1 1", "3 -1 1", ""] {
            assert_eq!(meter::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn align_earlier_track_only() {
        assert_eq!(drift::alignment(100, 10100, 3840), Some((0, 160)));
        assert_eq!(drift::alignment(10100, 100, 3840), Some((1, 160)));
        assert_eq!(drift::alignment(1, 240001, 3840), None);
    }

    #[test]
    fn different_callback_sizes_at_equal_rate_need_no_correction() {
        let mut drift = drift::Drift::default();
        for i in 0..30000u64 {
            let lead = |period| {
                let count = i * 960 / period * period;
                drift::clock_lead(count, 48000, std::time::Duration::from_micros(count * 1_000_000 / 48000))
            };
            assert_eq!(drift.correction([lead(128), lead(1024)], [350, 850]), None);
        }
    }

    #[test]
    fn bounded_skew_over_ten_minutes() {
        for sign in [-1, 1] {
            let mut drift = drift::Drift::default();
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
    fn a_squeezed_frame_keeps_its_ends_and_interpolates_between() {
        let input: Vec<i16> = (0..=FRAME_SAMPLES as i16).map(|i| i * 10).collect();
        let mut out = [0; FRAME_SAMPLES];
        drift::squeeze(&input, &mut out);
        assert_eq!((out[0], out[FRAME_SAMPLES - 1]), (0, FRAME_SAMPLES as i16 * 10));
        assert!(out.windows(2).all(|w| w[1] > w[0]));
        let mut short = [0; 2];
        drift::squeeze(&[0, 100, 200], &mut short);
        assert_eq!(short, [0, 200]);
    }
    #[test]
    fn suppresses_aliases_and_preserves_speech_band() {
        for rate in [44100, 48000] {
            let rms = |hz: f32| {
                let mut r = Resampler::new(rate, SAMPLE_RATE);
                let mut out = Vec::new();
                for i in 0..rate {
                    r.push((std::f32::consts::TAU * hz * (i as f32 / rate as f32)).sin(), |v| out.push(v));
                }
                let data = &out[100..];
                (data.iter().map(|v| v * v).sum::<f32>() / data.len() as f32).sqrt()
            };
            assert!((0.69..0.72).contains(&rms(1000.)));
            assert!(rms(12000.) < 0.005);
        }
    }
    #[test]
    fn fractional_input_keeps_its_clock_and_drops_old_signal_after_gap() {
        let mut r = Resampler::new(44100, SAMPLE_RATE);
        let mut count = 0;
        for _ in 0..44100 {
            r.push(1., |_| count += 1);
        }
        assert_eq!(count, 16000);
        r.gap();
        for _ in 0..441 {
            r.push(0., |v| assert_eq!(v, 0.));
        }
    }
}
