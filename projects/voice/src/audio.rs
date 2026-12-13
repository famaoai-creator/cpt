//! Shared PCM framing, synthesis validation and voice activity.
use super::{Result, SAMPLE_RATE};
use cpt_client::pcm::{FRAME_MS, FRAME_SAMPLES as FRAME, PACKET_BYTES};
use hound::{SampleFormat, WavReader, WavSpec};
use serde_json::Value;
use std::collections::VecDeque;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
pub(super) const MAX_TURN_SAMPLES: u32 = SAMPLE_RATE * 30;
pub(super) const MONO: WavSpec = WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: SampleFormat::Int };
const DEFAULT_END_SILENCE_MS: u64 = 500;
pub(super) fn read_synthesis(path: &std::path::Path) -> Result<Vec<i16>> {
    let wav = WavReader::open(path)?;
    if wav.spec() != MONO || !(1..=MAX_TURN_SAMPLES).contains(&wav.duration()) {
        return Err("expected nonempty TTS PCM16 mono at 16 kHz, at most 30 seconds".into());
    }
    Ok(wav.into_samples::<i16>().collect::<std::result::Result<_, _>>()?)
}
fn threshold(config: &Value) -> Result<u16> {
    Ok(config["vad_peak"].as_u64().filter(|n| (1..=32768).contains(n)).ok_or("vad_peak must be between 1 and 32768")? as u16)
}

#[derive(Clone, Copy)]
pub(super) enum VoiceActivity {
    Peak(u16),
    Rms(u16),
}

impl VoiceActivity {
    pub(super) fn from_settings(config: &Value) -> Result<Self> {
        let Some(rms) = config.get("vad_rms") else {
            return Ok(Self::Peak(threshold(config)?));
        };
        if config.get("vad_peak").is_some() {
            return Err("choose either vad_peak or vad_rms for voice activity".into());
        }
        let rms = rms.as_u64().filter(|level| (1..=32768).contains(level)).ok_or("vad_rms must be between 1 and 32768")?;
        Ok(Self::Rms(rms as u16))
    }

    pub(super) fn detects(self, samples: &[i16]) -> bool {
        match self {
            Self::Peak(level) => samples.iter().any(|sample| sample.unsigned_abs() >= level),
            Self::Rms(level) => {
                let energy = samples.iter().map(|&sample| i64::from(sample).pow(2) as u64).sum::<u64>();
                !samples.is_empty() && energy >= u64::from(level).pow(2) * samples.len() as u64
            }
        }
    }
}

pub(super) fn end_silence_ms(config: &Value) -> Result<u64> {
    match config.get("end_silence_ms") {
        None => Ok(DEFAULT_END_SILENCE_MS),
        Some(value) => value.as_u64().filter(|ms| (100..=1500).contains(ms)).ok_or("end_silence_ms must be between 100 and 1500".into()),
    }
}

pub(super) async fn read_input(mut input: impl AsyncReadExt + Unpin, tx: mpsc::Sender<Vec<i16>>) -> Result<()> {
    let mut sequence = 0_u64;
    loop {
        let kind = input.read_u8().await?;
        let size = input.read_u32_le().await? as usize;
        match (kind, size) {
            (1, 18..=PACKET_BYTES) if size.is_multiple_of(2) => {
                if input.read_u64_le().await? != sequence || input.read_u64_le().await? != sequence * FRAME_MS {
                    return Err("invalid voice PCM sequence".into());
                }
                let mut pcm = [0; FRAME * 2];
                input.read_exact(&mut pcm[..size - 16]).await?;
                let samples = pcm[..size - 16].as_chunks::<2>().0.iter().map(|&pair| i16::from_le_bytes(pair)).collect();
                tx.send(samples).await.map_err(|_| "voice input closed")?;
                sequence += 1;
            }
            (2, 14) => {
                let mut raw = [0; 14];
                input.read_exact(&mut raw).await?;
                if &raw == br#"{"type":"end"}"# {
                    return Ok(());
                }
                return Err("invalid voice end packet".into());
            }
            _ => return Err("invalid voice input packet".into()),
        }
    }
}

/// Sequence and clock use the wire frame size even for the last short chunk.
pub(super) async fn send_pcm(output: &mut (impl AsyncWriteExt + Unpin), sequence: u64, response: Option<u64>, samples: &[i16]) -> Result<()> {
    if samples.is_empty() || samples.len() > FRAME {
        return Err("invalid audio frame length".into());
    }
    let mut body = [0; 24 + FRAME * 2];
    body[..8].copy_from_slice(&sequence.to_le_bytes());
    body[8..16].copy_from_slice(&(sequence * FRAME_MS).to_le_bytes());
    let (kind, offset) = if let Some(id) = response {
        body[16..24].copy_from_slice(&id.to_le_bytes());
        (3, 24)
    } else {
        (1, 16)
    };
    for (pair, sample) in body[offset..].as_chunks_mut::<2>().0.iter_mut().zip(samples) {
        *pair = sample.to_le_bytes();
    }
    packet(output, kind, &body[..offset + samples.len() * 2]).await
}

pub(super) async fn packet(output: &mut (impl AsyncWriteExt + Unpin), kind: u8, body: &[u8]) -> Result<()> {
    output.write_u8(kind).await?;
    output.write_u32_le(body.len() as u32).await?;
    output.write_all(body).await?;
    output.flush().await?;
    Ok(())
}

pub(super) fn pre_roll_ms(config: &Value) -> Result<u64> {
    config
        .get("pre_roll_ms")
        .map_or(Some(240), Value::as_u64)
        .filter(|ms| *ms <= 1000 && ms.is_multiple_of(FRAME_MS))
        .ok_or_else(|| "pre_roll_ms must be a multiple of 20 between 0 and 1000".into())
}

/// Inactive frames are kept only until the next onset. They never trigger
/// an utterance, an interruption or an additional turn at EOF.
pub(super) struct Utterance {
    history: VecDeque<i16>,
    limit: usize,
    turn: Vec<i16>,
    quiet: usize,
    end: usize,
}
impl Utterance {
    pub(super) fn new(pre_roll_ms: u64, end_silence_ms: u64) -> Self {
        let limit = pre_roll_ms as usize * SAMPLE_RATE as usize / 1000;
        Self { history: VecDeque::with_capacity(limit), limit, turn: Vec::new(), quiet: 0, end: end_silence_ms as usize * SAMPLE_RATE as usize / 1000 }
    }
    pub(super) fn is_empty(&self) -> bool {
        self.turn.is_empty()
    }
    pub(super) fn push(&mut self, samples: Vec<i16>, active: bool) {
        if self.is_empty() && !active {
            for sample in samples {
                if self.limit == 0 {
                    break;
                }
                if self.history.len() == self.limit {
                    self.history.pop_front();
                }
                self.history.push_back(sample);
            }
            return;
        }
        if self.is_empty() {
            self.turn.extend(self.history.drain(..));
        }
        if active {
            self.quiet = 0;
        } else {
            self.quiet += samples.len();
        }
        self.turn.extend(samples);
    }
    pub(super) fn take_if_ready(&mut self, eof: bool) -> Option<Vec<i16>> {
        if self.is_empty() || (!eof && self.quiet < self.end && self.turn.len() < MAX_TURN_SAMPLES as usize) {
            return None;
        }
        self.quiet = 0;
        Some(std::mem::take(&mut self.turn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_is_used_once_and_quiet_time_is_sample_based() {
        let mut u = Utterance::new(40, 100);
        for i in 1..=4 {
            u.push(vec![i; FRAME], false);
        }
        assert!(u.is_empty());
        u.push(vec![900; FRAME], true);
        u.push(vec![0; 1599], false);
        assert!(u.take_if_ready(false).is_none());
        u.push(vec![0], false);
        let first = u.take_if_ready(false).unwrap();
        assert_eq!((first[0], first[FRAME], first[2 * FRAME]), (3, 4, 900));
        u.push(vec![10], true);
        assert_eq!(u.take_if_ready(true).unwrap(), [10]);
        u.push(vec![3; FRAME], false);
        assert!(u.take_if_ready(true).is_none());
    }
    #[test]
    fn pre_roll_is_optional_and_bounded() {
        for ms in [1, 1020] {
            assert!(pre_roll_ms(&serde_json::json!({"pre_roll_ms":ms})).is_err());
        }
        let mut u = Utterance::new(0, 100);
        u.push(vec![1; FRAME], false);
        u.push(vec![2], true);
        assert_eq!(u.take_if_ready(true).unwrap(), [2]);
    }
}
