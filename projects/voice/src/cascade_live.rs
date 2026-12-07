use super::cascade::{synthesize, threshold, Reasoner, Worker, MAX_TURN_SAMPLES, MONO};
use super::{required, stream::join_streams, validate, Result, Stt};
use hound::{WavReader, WavWriter};
use serde_json::{json, Value};
use std::{future::Future, path::Path, pin::Pin, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::{sleep_until, Instant};

const FRAME: usize = 320;
const FRAME_DURATION: Duration = Duration::from_millis(20);
const DEFAULT_END_SILENCE_MS: u64 = 500;
type Job<'a> = Pin<Box<dyn Future<Output = Result<JobResult>> + 'a>>;

enum JobResult {
    Recognized(String),
    Synthesized { text: String, pcm: Vec<i16> },
}

struct Response {
    id: u64,
    text: String,
    pcm: Vec<i16>,
    offset: usize,
    due: Instant,
    paused: bool,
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
            return Err("choose either vad_peak or vad_rms for live voice activity".into());
        }
        let rms = rms
            .as_u64()
            .filter(|level| (1..=32768).contains(level))
            .ok_or("vad_rms must be between 1 and 32768")?;
        Ok(Self::Rms(rms as u16))
    }

    pub(super) fn detects(self, samples: &[i16]) -> bool {
        match self {
            Self::Peak(level) => samples.iter().any(|sample| sample.unsigned_abs() >= level),
            Self::Rms(level) => {
                let energy = samples
                    .iter()
                    .map(|&sample| i64::from(sample).pow(2) as u64)
                    .sum::<u64>();
                !samples.is_empty() && energy >= u64::from(level).pow(2) * samples.len() as u64
            }
        }
    }
}

pub(super) fn worker(settings: &Value, profile: &str) -> Result<()> {
    let config = &settings["cascade"][profile];
    let stt = Stt::new(&settings["providers"][required(config, "stt")?])?;
    let reasoning = Worker::new(&config["reasoning"])?;
    let tts = Worker::new(&config["tts"])?;
    let vad = VoiceActivity::from_settings(config)?;
    let end_silence_frames = match config.get("end_silence_ms") {
        None => DEFAULT_END_SILENCE_MS,
        Some(value) => value
            .as_u64()
            .filter(|ms| (100..=1500).contains(ms))
            .ok_or("end_silence_ms must be between 100 and 1500")?,
    }
    .div_ceil(20) as usize;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let reasoning = reasoning.reasoner(stt.language).await?;
        let (tx, rx) = mpsc::channel(4);
        let mut output = tokio::io::stdout();
        packet(&mut output, 2, br#"{"type":"ready"}"#).await?;
        join_streams(
            read_input(tokio::io::stdin(), tx),
            run(rx, output, &stt, &reasoning, &tts, vad, end_silence_frames),
        )
        .await
    });
    runtime.shutdown_background();
    result.map(|_| ())
}

pub(super) async fn read_input(
    mut input: impl AsyncReadExt + Unpin,
    tx: mpsc::Sender<Vec<i16>>,
) -> Result<()> {
    let mut sequence = 0_u64;
    loop {
        let kind = input.read_u8().await?;
        let size = input.read_u32_le().await? as usize;
        match (kind, size) {
            (1, 18..=656) if size.is_multiple_of(2) => {
                if input.read_u64_le().await? != sequence
                    || input.read_u64_le().await? != sequence * 20
                {
                    return Err("invalid cascade PCM sequence".into());
                }
                let mut pcm = [0; FRAME * 2];
                input.read_exact(&mut pcm[..size - 16]).await?;
                let samples = pcm[..size - 16]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&pair| i16::from_le_bytes(pair))
                    .collect();
                tx.send(samples).await.map_err(|_| "cascade input closed")?;
                sequence += 1;
            }
            (2, 14) => {
                let mut raw = [0; 14];
                input.read_exact(&mut raw).await?;
                if &raw == br#"{"type":"end"}"# {
                    return Ok(());
                }
                return Err("invalid cascade end packet".into());
            }
            _ => return Err("invalid cascade input packet".into()),
        }
    }
}

async fn recognize(stt: &Stt<'_>, wav: &Path, samples: Vec<i16>) -> Result<JobResult> {
    let mut writer = WavWriter::create(wav, MONO)?;
    let duration = samples.len() as u64;
    for sample in samples {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    let segments = tokio::time::timeout(Duration::from_secs(6), stt.run(wav, "microphone"))
        .await
        .map_err(|_| "live turn transcription timed out")??;
    validate(&segments, "microphone", duration.div_ceil(16))?;
    let text = segments
        .into_iter()
        .map(|segment| segment.text)
        .collect::<Vec<_>>()
        .join(" ");
    Ok(JobResult::Recognized(text))
}

async fn make_reply(
    reasoning: &Reasoner<'_, '_>,
    tts: &Worker<'_>,
    language: &str,
    wav: &Path,
    request: Value,
) -> Result<JobResult> {
    let reply = synthesize(reasoning, tts, language, request, wav).await?;
    let audio = WavReader::open(wav)?;
    if audio.spec() != MONO || !(1..=MAX_TURN_SAMPLES).contains(&audio.duration()) {
        return Err("invalid live synthesis output PCM format or length".into());
    }
    let pcm = audio
        .into_samples::<i16>()
        .collect::<std::result::Result<_, _>>()?;
    Ok(JobResult::Synthesized {
        text: reply.text,
        pcm,
    })
}

fn normalized(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|ch| match ch {
            '０'..='９' => char::from(b'0' + (ch as u32 - '０' as u32) as u8),
            _ => ch,
        })
        .collect();
    const CLOCK_HOURS: [&str; 25] = [
        "零",
        "一",
        "二",
        "三",
        "四",
        "五",
        "六",
        "七",
        "八",
        "九",
        "十",
        "十一",
        "十二",
        "十三",
        "十四",
        "十五",
        "十六",
        "十七",
        "十八",
        "十九",
        "二十",
        "二十一",
        "二十二",
        "二十三",
        "二十四",
    ];
    let mut result = String::with_capacity(text.len());
    for part in text.split_inclusive('時') {
        if let Some(prefix) = part.strip_suffix('時') {
            let number = prefix.trim_end_matches(|ch| {
                matches!(
                    ch,
                    '零' | '一'
                        | '二'
                        | '三'
                        | '四'
                        | '五'
                        | '六'
                        | '七'
                        | '八'
                        | '九'
                        | '十'
                        | '百'
                        | '千'
                )
            });
            let numeral = &prefix[number.len()..];
            if let Some(hour) = CLOCK_HOURS.iter().position(|value| *value == numeral) {
                result.push_str(number);
                result.push_str(&hour.to_string());
                result.push('時');
                continue;
            }
        }
        result.push_str(part);
    }
    result
}

fn confirms_interrupt(speech: &str, response: &str) -> bool {
    let heard = normalized(speech);
    if matches!(
        heard.as_str(),
        "" | "はい" | "うん" | "ええ" | "なるほど" | "yes" | "yeah" | "mhm"
    ) {
        return false;
    }
    heard.chars().count() < 4 || !normalized(response).contains(&heard)
}

async fn run(
    mut input: mpsc::Receiver<Vec<i16>>,
    mut output: impl AsyncWriteExt + Unpin,
    stt: &Stt<'_>,
    reasoning: &Reasoner<'_, '_>,
    tts: &Worker<'_>,
    vad: VoiceActivity,
    end_silence_frames: usize,
) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let mut turn = Vec::new();
    let mut silence = 0;
    let mut last_voice = Instant::now();
    let mut input_samples = 0_u64;
    let mut last_voice_sample = 0;
    let mut reply_from = (last_voice, last_voice_sample);
    let mut queued = None;
    let mut finished = false;
    let mut job: Option<Job<'_>> = None;
    let mut response: Option<Response> = None;
    let mut next_id = 1;
    let mut sequence = 0_u64;
    let mut conversation = reasoning.conversation();
    loop {
        if job.is_none() {
            if let Some((samples, voice_end, end_sample)) = queued.take() {
                reply_from = (voice_end, end_sample);
                let turn_dir = tempfile::tempdir_in(scratch.path())?;
                job = Some(Box::pin(async move {
                    recognize(stt, &turn_dir.path().join("input.wav"), samples).await
                }));
            } else if finished && response.is_none() {
                reasoning.finish().await?;
                return packet(&mut output, 2, br#"{"type":"end"}"#).await;
            }
        }
        let due = response
            .as_ref()
            .filter(|response| !response.paused)
            .map(|response| response.due);
        tokio::select! {
            sample = input.recv(), if !finished => {
                if let Some(samples) = sample {
                    input_samples += samples.len() as u64;
                    let active = vad.detects(&samples);
                    if active {
                        last_voice = Instant::now();
                        last_voice_sample = input_samples;
                        silence = 0;
                        if turn.is_empty() && job.is_none() {
                            if let Some(response) = response.as_mut().filter(|response| !response.paused) {
                                control(&mut output, json!({"type":"speech_candidate","id":response.id})).await?;
                                response.paused = true;
                            }
                        }
                    } else if !turn.is_empty() {
                        silence += 1;
                    }
                    if active || !turn.is_empty() {
                        turn.extend(samples);
                    }
                } else {
                    finished = true;
                }
                if !turn.is_empty() && (finished || silence >= end_silence_frames || turn.len() >= MAX_TURN_SAMPLES as usize) {
                    if queued.replace((std::mem::take(&mut turn), last_voice, last_voice_sample)).is_some() {
                        return Err("cascade exceeded one queued utterance while processing".into());
                    }
                    silence = 0;
                }
            }
            result = async { job.as_mut().expect("guarded running turn").await }, if job.is_some() => {
                job = None;
                match result? {
                    JobResult::Recognized(text) => {
                        if let Some(active) = response.as_mut() {
                            if !active.paused {
                                control(&mut output, json!({"type":"speech_candidate","id":active.id})).await?;
                            }
                            if !confirms_interrupt(&text, &active.text) {
                                if !turn.is_empty() || queued.is_some() {
                                    // A newer utterance may still cancel the paused response.
                                    active.paused = true;
                                    continue;
                                }
                                control(&mut output, json!({"type":"speech_decision","id":active.id,"verdict":"resume"})).await?;
                                active.paused = false;
                                active.due = Instant::now();
                                continue;
                            }
                            control(&mut output, json!({"type":"speech_decision","id":active.id,"verdict":"cancel"})).await?;
                            response = None;
                        }
                        if !text.trim().is_empty() {
                            let request = conversation.request(&text);
                            let turn_dir = tempfile::tempdir_in(scratch.path())?;
                            job = Some(Box::pin(async move {
                                make_reply(reasoning, tts, stt.language, &turn_dir.path().join("reply.wav"), request).await
                            }));
                        }
                    }
                    JobResult::Synthesized { text, pcm } => {
                        let paused = !turn.is_empty() || queued.is_some();
                        control(&mut output, json!({"type":"response_begin","id":next_id,
                            "last_voice_to_response_ms":reply_from.0.elapsed().as_millis(),
                            "input_end_sample":reply_from.1})).await?;
                        control(&mut output, json!({"type":"caption","seq":next_id,"response_id":next_id,"text":text})).await?;
                        if paused {
                            control(&mut output, json!({"type":"speech_candidate","id":next_id})).await?;
                        }
                        response = Some(Response { id: next_id, text, pcm, offset: 0, due: Instant::now(), paused });
                        next_id += 1;
                    }
                }
            }
            () = async { sleep_until(due.expect("guarded response deadline")).await }, if due.is_some() => {
                let active = response.as_mut().ok_or("missing active response")?;
                let end = (active.offset + FRAME).min(active.pcm.len());
                let mut frame = [0; 24 + FRAME * 2];
                frame[..8].copy_from_slice(&sequence.to_le_bytes());
                frame[8..16].copy_from_slice(&(sequence * 20).to_le_bytes());
                frame[16..24].copy_from_slice(&active.id.to_le_bytes());
                for (encoded, sample) in frame[24..].as_chunks_mut::<2>().0.iter_mut().zip(&active.pcm[active.offset..end]) {
                    *encoded = sample.to_le_bytes();
                }
                packet(&mut output, 3, &frame[..24 + (end - active.offset) * 2]).await?;
                sequence += 1;
                active.offset = end;
                active.due += FRAME_DURATION;
                let now = Instant::now();
                if active.due + FRAME_DURATION <= now {
                    // Resume from the current clock after a stall rather than sending a burst.
                    active.due = now + FRAME_DURATION;
                }
                if end == active.pcm.len() {
                    control(&mut output, json!({"type":"response_end","id":active.id})).await?;
                    response = None;
                }
            }
        }
    }
}

async fn control(output: &mut (impl AsyncWriteExt + Unpin), value: Value) -> Result<()> {
    packet(output, 2, &serde_json::to_vec(&value)?).await
}

pub(super) async fn packet(
    output: &mut (impl AsyncWriteExt + Unpin),
    kind: u8,
    body: &[u8],
) -> Result<()> {
    output.write_u8(kind).await?;
    output.write_u32_le(body.len() as u32).await?;
    output.write_all(body).await?;
    output.flush().await?;
    Ok(())
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    #[test]
    fn japanese_clock_spellings_do_not_turn_echo_into_an_interruption() {
        let response = "明日の会議は午前9時です。資料をご確認ください。";
        assert!(!confirms_interrupt("明日の会議は午前九時です。", response));
        assert!(!confirms_interrupt("明日の会議は午前９時です。", response));
        assert!(confirms_interrupt("明日の会議は午前十時です。", response));
        assert!(confirms_interrupt("明日の会議は午後九時です。", response));
        assert!(confirms_interrupt(
            "明日の会議は午前三十九時です。",
            response
        ));
        assert!(!confirms_interrupt("午後二十一時です。", "午後21時です。"));
    }

    #[test]
    fn rms_ignores_an_isolated_peak_but_detects_continuous_speech() {
        let rms = VoiceActivity::from_settings(&json!({"vad_rms": 200})).unwrap();
        let peak = VoiceActivity::from_settings(&json!({"vad_peak": 200})).unwrap();
        let mut click = [0; FRAME];
        click[0] = 2000;
        assert!(peak.detects(&click));
        assert!(!rms.detects(&click));
        assert!(rms.detects(&[-200; FRAME]));
        assert!(!rms.detects(&[]));
        assert!(VoiceActivity::from_settings(&json!({"vad_rms": 200, "vad_peak": 200})).is_err());
    }
}
