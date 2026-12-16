//! Real-time presentation bridge fusing `cpt` compartment state, WAV TTS lip-sync,
//! and `cpt.voice-presentation/1` live streams into `cpt.companion-event/1`.

use crate::state::{CompanionState, Expression, Phase};
use cpt_client::pcm::{meter, peak, samples};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const EVENT_SCHEMA: &str = "cpt.companion-event/1";
pub const VOICE_PRESENTATION_SCHEMA: &str = "cpt.voice-presentation/1";
pub const MAX_WAV_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_WAV_EVENTS: usize = 15_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionEvent {
    pub schema: String,
    pub seq: u64,
    pub generation: u64,
    pub pts_us: u64,
    pub compartment: String,
    pub source: String,
    pub phase: Phase,
    pub expression: Expression,
    pub mouth: u16,
    pub clock: String,
    pub ai_proxy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

pub struct FusionEngine {
    base: CompanionState,
    seq: u64,
    generation: u64,
    last_voice_seq: Option<u64>,
    last_voice_gen: Option<u64>,
}

impl FusionEngine {
    pub fn new(base: CompanionState) -> Self {
        let generation = base.generation;
        Self { base, seq: 0, generation, last_voice_seq: None, last_voice_gen: None }
    }

    pub fn base(&self) -> &CompanionState {
        &self.base
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn make_event(&mut self, cue: CueInput<'_>) -> CompanionEvent {
        let seq = self.seq;
        self.seq += 1;
        let held = self.base.phase == Phase::Held;
        let (final_phase, final_expr, final_mouth) = if held { (Phase::Held, Expression::Alert, 0) } else { (cue.phase, cue.expression, cue.mouth.min(1000)) };
        CompanionEvent {
            schema: EVENT_SCHEMA.into(),
            seq,
            generation: self.generation,
            pts_us: cue.pts_us,
            compartment: self.base.compartment.clone(),
            source: cue.source.into(),
            phase: final_phase,
            expression: final_expr,
            mouth: final_mouth,
            clock: cue.clock.into(),
            ai_proxy: true,
            character_id: Some(self.base.character.id.clone()),
            caption: cue.caption,
        }
    }

    /// Emit the current compartment snapshot as a presentation event.
    pub fn emit_snapshot(&mut self, pts_us: u64) -> CompanionEvent {
        let phase = self.base.phase;
        let expr = self.base.expression;
        let caption = self.base.caption.clone();
        self.make_event(CueInput { pts_us, source: "snapshot", phase, expression: expr, mouth: 0, clock: "snapshot", caption })
    }

    /// Update the underlying compartment state. Switching compartments, switching packs,
    /// or entering `Held` increments `generation`, invalidates prior voice turns, and resets `mouth` to 0.
    pub fn update_base(&mut self, next: CompanionState, pts_us: u64) -> CompanionEvent {
        let switched_compartment = next.compartment != self.base.compartment;
        let switched_pack = next.character.id != self.base.character.id;
        let entered_hold = next.phase == Phase::Held && self.base.phase != Phase::Held;
        if switched_compartment || switched_pack || entered_hold {
            self.generation += 1;
            self.last_voice_seq = None;
            self.last_voice_gen = None;
        }
        self.base = next;
        let phase = self.base.phase;
        let expr = self.base.expression;
        let caption = self.base.caption.clone();
        self.make_event(CueInput { pts_us, source: "snapshot", phase, expression: expr, mouth: 0, clock: "snapshot", caption })
    }

    /// Interrupt any active speech/mouth motion and advance generation immediately.
    pub fn interrupt(&mut self, pts_us: u64, caption: Option<String>) -> CompanionEvent {
        self.generation += 1;
        self.last_voice_seq = None;
        self.last_voice_gen = None;
        self.make_event(CueInput {
            pts_us,
            source: "snapshot",
            phase: Phase::Interrupted,
            expression: Expression::Listening,
            mouth: 0,
            clock: "snapshot",
            caption,
        })
    }

    /// Emit a direct presentation cue (e.g. local reply speaking/thinking status), honoring hold precedence.
    pub fn emit_custom(&mut self, cue: CueInput<'_>) -> CompanionEvent {
        self.make_event(cue)
    }

    /// Accept one `cpt.voice-presentation/1` cue from `cpt-voice --events`.
    /// Validates every field before updating sequence state; drops out-of-order sequences
    /// and older voice generations; enforces hold precedence.
    pub fn accept_voice_presentation(&mut self, cue: &Value) -> Option<CompanionEvent> {
        if cue["schema"].as_str() != Some(VOICE_PRESENTATION_SCHEMA) {
            return None;
        }
        let v_seq = cue["seq"].as_u64()?;
        let v_gen = cue["generation"].as_u64()?;
        let pts_us = cue["pts_us"].as_u64()?;
        let mouth_raw = cue["mouth"].as_u64()?;
        if mouth_raw > 1000 {
            return None;
        }
        let clock = cue["clock"].as_str()?;
        if clock != "worker" && clock != "cpal" {
            return None;
        }
        let state_str = cue["state"].as_str()?;
        let mapped = match state_str {
            "starting" => Some((self.base.phase, self.base.expression, 0)),
            "listening" => Some((Phase::Listening, Expression::Listening, 0)),
            "thinking" => Some((Phase::Thinking, Expression::Thinking, 0)),
            "responding" => Some((Phase::Responding, Expression::Neutral, 0)),
            "checking" => Some((Phase::Checking, Expression::Thinking, 0)),
            "speaking" => Some((Phase::Speaking, Expression::Joy, mouth_raw as u16)),
            "interrupted" | "ended" => None,
            _ => return None,
        };

        if self.last_voice_seq.is_some_and(|prev| v_seq <= prev) {
            return None;
        }
        if self.last_voice_gen.is_some_and(|prev| v_gen < prev) {
            return None;
        }
        self.last_voice_seq = Some(v_seq);

        if self.base.phase == Phase::Held {
            self.last_voice_gen = Some(v_gen);
            return Some(self.make_event(CueInput {
                pts_us,
                source: "voice-live",
                phase: Phase::Held,
                expression: Expression::Alert,
                mouth: 0,
                clock,
                caption: self.base.caption.clone(),
            }));
        }

        let gen_advanced = self.last_voice_gen.is_some_and(|prev| v_gen > prev);
        self.last_voice_gen = Some(v_gen);

        if state_str == "interrupted" {
            self.generation += 1;
            return Some(self.make_event(CueInput {
                pts_us,
                source: "voice-live",
                phase: Phase::Interrupted,
                expression: Expression::Listening,
                mouth: 0,
                clock,
                caption: None,
            }));
        }

        if gen_advanced {
            self.generation += 1;
        }

        if state_str == "ended" {
            self.generation += 1;
            return Some(self.make_event(CueInput {
                pts_us,
                source: "voice-live",
                phase: Phase::Ended,
                expression: self.base.expression,
                mouth: 0,
                clock,
                caption: self.base.caption.clone(),
            }));
        }

        let (phase, expression, mouth) = mapped?;
        Some(self.make_event(CueInput { pts_us, source: "voice-live", phase, expression, mouth, clock, caption: None }))
    }

    /// Generate lip-sync `cpt.companion-event/1` frames from a 16-bit PCM WAV buffer.
    pub fn wav_to_events(&mut self, wav_bytes: &[u8], frame_ms: u64) -> Result<Vec<CompanionEvent>, String> {
        if !(10..=200).contains(&frame_ms) {
            return Err(format!("frame_ms {frame_ms} out of range (10..=200)"));
        }
        if wav_bytes.len() > MAX_WAV_BYTES {
            return Err(format!("WAV exceeds {MAX_WAV_BYTES} byte limit"));
        }
        let (sample_rate, channels, pcm) = parse_pcm16_wav(wav_bytes)?;

        if self.base.phase == Phase::Held {
            let caption = self.base.caption.clone();
            return Ok(vec![self.make_event(CueInput {
                pts_us: 0,
                source: "tts-wav",
                phase: Phase::Held,
                expression: Expression::Alert,
                mouth: 0,
                clock: "wav",
                caption,
            })]);
        }

        self.generation += 1;
        self.last_voice_seq = None;
        self.last_voice_gen = None;

        let bytes_per_sample_frame = usize::from(channels) * 2;
        let samples_per_frame = (u64::from(sample_rate) * frame_ms / 1000).max(1) as usize;
        let chunk_bytes = samples_per_frame * bytes_per_sample_frame;
        let estimated_frames = pcm.len().div_ceil(chunk_bytes);
        if estimated_frames + 1 > MAX_WAV_EVENTS {
            return Err(format!("WAV frame count {} exceeds {MAX_WAV_EVENTS} frame limit", estimated_frames + 1));
        }
        let mut out = Vec::with_capacity(estimated_frames + 1);
        let mut frame_index: u64 = 0;

        for chunk in pcm.chunks(chunk_bytes) {
            let pts_us = frame_index * frame_ms * 1000;
            let level = meter::level_pcm16(peak(samples(chunk)));
            let mouth = (level.saturating_sub(5) * 4).min(1000) as u16;
            let (phase, expression) = if mouth > 0 { (Phase::Speaking, Expression::Joy) } else { (Phase::Responding, Expression::Neutral) };
            out.push(self.make_event(CueInput { pts_us, source: "tts-wav", phase, expression, mouth, clock: "wav", caption: None }));
            frame_index += 1;
        }

        let end_pts = frame_index * frame_ms * 1000;
        let base_phase = self.base.phase;
        let base_expr = self.base.expression;
        let caption = self.base.caption.clone();
        out.push(self.make_event(CueInput { pts_us: end_pts, source: "tts-wav", phase: base_phase, expression: base_expr, mouth: 0, clock: "wav", caption }));
        Ok(out)
    }
}

pub struct CueInput<'a> {
    pub pts_us: u64,
    pub source: &'a str,
    pub phase: Phase,
    pub expression: Expression,
    pub mouth: u16,
    pub clock: &'a str,
    pub caption: Option<String>,
}

fn parse_pcm16_wav(bytes: &[u8]) -> Result<(u32, u16, &[u8]), String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("invalid WAV header: expected RIFF/WAVE".into());
    }
    let mut offset = 12usize;
    let mut fmt_rate: Option<u32> = None;
    let mut fmt_channels: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([bytes[offset + 4], bytes[offset + 5], bytes[offset + 6], bytes[offset + 7]]) as usize;
        let body_start = offset + 8;
        let body_end = body_start.checked_add(size).ok_or("WAV chunk size overflow")?;
        if body_end > bytes.len() {
            return Err("WAV chunk truncated".into());
        }
        let body = &bytes[body_start..body_end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err("WAV fmt chunk too short".into());
            }
            let audio_format = u16::from_le_bytes([body[0], body[1]]);
            let channels = u16::from_le_bytes([body[2], body[3]]);
            let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            if audio_format != 1 {
                return Err(format!("unsupported WAV audio format {audio_format}: expected PCM (1)"));
            }
            if !(1..=2).contains(&channels) {
                return Err(format!("unsupported WAV channel count {channels}: expected 1 or 2"));
            }
            if !(8000..=96000).contains(&sample_rate) {
                return Err(format!("unsupported WAV sample rate {sample_rate}: expected 8000..=96000"));
            }
            if bits != 16 {
                return Err(format!("unsupported WAV bit depth {bits}: expected 16-bit PCM"));
            }
            fmt_rate = Some(sample_rate);
            fmt_channels = Some(channels);
        } else if id == b"data" {
            data_slice = Some(body);
        }
        let padded = size + (size & 1);
        offset = body_start.checked_add(padded).ok_or("WAV offset overflow")?;
        if fmt_rate.is_some() && data_slice.is_some() {
            break;
        }
    }

    match (fmt_rate, fmt_channels, data_slice) {
        (Some(rate), Some(ch), Some(data)) => Ok((rate, ch, data)),
        _ => Err("WAV missing fmt or data chunk".into()),
    }
}
