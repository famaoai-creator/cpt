//! PCM contract for the CPT audio pipes. No device handles or OS dependencies.
pub const SAMPLE_RATE: u32 = 16_000;
pub const FRAME_MS: u64 = 20;
pub const FRAME_SAMPLES: usize = SAMPLE_RATE as usize * FRAME_MS as usize / 1000;
pub const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
pub const PACKET_BYTES: usize = 16 + FRAME_BYTES;

/// Streaming linear interpolation for speech. Phase is retained across packets.
/// This is not a band-limited converter. Rates must be positive.
pub struct Resampler {
    step: u64,
    rate: u64,
    phase: u64,
    previous: Option<f32>,
}

impl Resampler {
    pub fn new(input: u32, output: u32) -> Self {
        assert!(input != 0 && output != 0);
        Self { step: input.into(), rate: output.into(), phase: input.into(), previous: None }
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
