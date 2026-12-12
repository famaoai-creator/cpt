//! Encode the meeting driver's interleaved 16-bit microphone and loopback samples.
const RATE: usize = 16_000;
const FRAME_BYTES: usize = 4;
pub const BYTES_PER_SECOND: usize = RATE * FRAME_BYTES;
const MAX_BYTES: usize = super::SEGMENT_SECONDS_MAX as usize * BYTES_PER_SECOND;

/// One bounded capture segment. Only a stopped recording may drop a partial last frame.
#[derive(Debug)]
pub struct Stereo<'a>(&'a [u8]);

impl<'a> Stereo<'a> {
    pub fn new(pcm: &'a [u8], stopped: bool) -> Result<Self, String> {
        if pcm.len() > MAX_BYTES {
            return Err("audio backend exceeded the segment limit".into());
        }
        let remainder = pcm.len() % FRAME_BYTES;
        if !stopped && (pcm.is_empty() || remainder != 0) {
            return Err("audio backend returned incomplete stereo PCM".into());
        }
        Ok(Self(&pcm[..pcm.len() - remainder]))
    }

    pub fn frames(&self) -> usize {
        self.0.len() / FRAME_BYTES
    }

    pub fn peaks(&self) -> (u16, u16) {
        self.0.as_chunks::<FRAME_BYTES>().0.iter().fold((0, 0), |(mic, loopback), frame| {
            (mic.max(i16::from_le_bytes([frame[0], frame[1]]).unsigned_abs()), loopback.max(i16::from_le_bytes([frame[2], frame[3]]).unsigned_abs()))
        })
    }

    pub fn wav(&self) -> Result<Vec<u8>, String> {
        pcm_wav(self.0, 2)
    }

    /// Each track (left microphone, right loopback) as its own mono WAV.
    pub fn split_wavs(&self) -> Result<[Vec<u8>; 2], String> {
        let pcm = self.0;
        let (mut mic, mut loopback) = (Vec::with_capacity(pcm.len() / 2), Vec::with_capacity(pcm.len() / 2));
        for frame in pcm.as_chunks::<FRAME_BYTES>().0 {
            mic.extend(&frame[..2]);
            loopback.extend(&frame[2..]);
        }
        Ok([pcm_wav(&mic, 1)?, pcm_wav(&loopback, 1)?])
    }
}

fn pcm_wav(pcm: &[u8], channels: u16) -> Result<Vec<u8>, String> {
    let align = 2 * channels;
    if pcm.is_empty() || !pcm.len().is_multiple_of(usize::from(align)) {
        return Err("audio backend returned incomplete PCM".into());
    }
    let size = u32::try_from(pcm.len()).map_err(|e| e.to_string())?;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * u32::from(align)).to_le_bytes());
    wav.extend(align.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(pcm);
    Ok(wav)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_preserves_frame_order_and_rejects_partial_frames() {
        assert!(Stereo::new(&[], false).is_err());
        assert!(Stereo::new(&[1, 0], false).is_err());
        let wav = Stereo::new(&[1, 0, 2, 0], false).unwrap().wav().unwrap();
        assert_eq!(&wav[22..24], &[2, 0]);
        assert_eq!(&wav[44..], &[1, 0, 2, 0]);
    }

    #[test]
    fn split_tracks_are_one_mono_wav_each() {
        let [mic, loopback] = Stereo::new(&[1, 0, 2, 0, 3, 0, 4, 0], false).unwrap().split_wavs().unwrap();
        for (wav, samples) in [(&mic, [1, 0, 3, 0]), (&loopback, [2, 0, 4, 0])] {
            assert_eq!(&wav[22..24], &[1, 0], "mono");
            assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32000, "bytes per second");
            assert_eq!(&wav[44..], &samples);
        }
    }

    #[test]
    fn only_a_stopped_segment_may_end_mid_frame_and_peaks_use_whole_frames() {
        let samples = [0, 128, 2, 0, 3, 0, 252, 255, 255, 127];
        assert!(Stereo::new(&samples, false).is_err());
        let segment = Stereo::new(&samples, true).unwrap();
        assert_eq!(segment.frames(), 2);
        assert_eq!(segment.peaks(), (32768, 4));
        assert_eq!(&segment.wav().unwrap()[44..], &samples[..8]);
        assert_eq!(Stereo::new(&samples[..2], true).unwrap().frames(), 0);
        let bytes = vec![0; MAX_BYTES + 1];
        assert!(Stereo::new(&bytes[..MAX_BYTES], false).is_ok());
        assert!(Stereo::new(&bytes, true).is_err());
    }
}
