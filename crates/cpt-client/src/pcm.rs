//! PCM contract for the CPT audio pipes. No device handles or OS dependencies.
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
        for pair in pcm.as_chunks::<2>().0 {
            self.push(i16::from_le_bytes(*pair) as f32 * gain / 32768., &mut emit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
