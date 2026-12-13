use super::audio::{end_silence_ms, packet, pre_roll_ms, read_input, read_synthesis, send_pcm, Utterance, VoiceActivity, MONO};
use super::cascade::{cascade_timeouts, synthesize, CascadeTimeouts};
use super::interruption::InterruptPolicy;
use super::workers::{timeout_message, Reasoner, Speech, Worker};
use super::{required, stream::join_streams, validate, Result, Stt};
use cpt_client::pcm::{FRAME_MS, FRAME_SAMPLES as FRAME};
use hound::WavWriter;
use serde_json::{json, Value};
use std::{future::Future, path::Path, pin::Pin, time::Duration};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::{sleep_until, Instant};

const FRAME_DURATION: Duration = Duration::from_millis(FRAME_MS);

type Job<'a> = Pin<Box<dyn Future<Output = Result<JobResult>> + 'a>>;

#[derive(Clone, Copy)]
struct Timing {
    end_silence_ms: u64,
    pre_roll_ms: u64,
    timeouts: CascadeTimeouts,
}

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

pub(super) fn worker(settings: &Value, profile: &str) -> Result<()> {
    let config = &settings["cascade"][profile];
    let stt = Stt::new(&settings["providers"][required(config, "stt")?])?;
    let reasoning = Worker::new(&config["reasoning"])?;
    let tts = Worker::new(&config["tts"])?;
    let vad = VoiceActivity::from_settings(config)?;
    let timing = Timing { end_silence_ms: end_silence_ms(config)?, pre_roll_ms: pre_roll_ms(config)?, timeouts: cascade_timeouts(config)? };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let result = runtime.block_on(async {
        let (reasoning, speech) = tokio::try_join!(reasoning.reasoner(stt.language), tts.speech(stt.language))?;
        let (tx, rx) = mpsc::channel(4);
        let mut output = tokio::io::stdout();
        packet(&mut output, 2, br#"{"type":"ready"}"#).await?;
        join_streams(read_input(tokio::io::stdin(), tx), run(rx, output, &stt, &reasoning, &speech, vad, timing)).await
    });
    runtime.shutdown_background();
    result.map(|_| ())
}

async fn recognize(stt: &Stt<'_>, wav: &Path, samples: Vec<i16>, timeout: Duration) -> Result<JobResult> {
    let mut writer = WavWriter::create(wav, MONO)?;
    let duration = samples.len() as u64;
    for sample in samples {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    let done = crate::stage("transcribing");
    let segments = tokio::time::timeout(timeout, stt.run(wav, "microphone")).await.map_err(|_| timeout_message("live turn transcription", timeout))??;
    done();
    validate(&segments, "microphone", duration.div_ceil(16))?;
    let text = segments.into_iter().map(|segment| segment.text).collect::<Vec<_>>().join(" ");
    Ok(JobResult::Recognized(text))
}

async fn make_reply(reasoning: &Reasoner<'_, '_>, tts: &Speech<'_, '_>, language: &str, wav: &Path, request: Value, timeout: Duration) -> Result<JobResult> {
    let reply = synthesize(reasoning, tts, language, request, wav, timeout).await?;
    let pcm = read_synthesis(wav)?;
    Ok(JobResult::Synthesized { text: reply.text, pcm })
}

type Pending = (Vec<i16>, Instant, u64);
fn enqueue(queued: &mut Option<Pending>, mut samples: Vec<i16>, end: Instant, at: u64) {
    if let Some((mut earlier, _, _)) = queued.take() {
        if earlier.len() + samples.len() <= super::audio::MAX_TURN_SAMPLES as usize {
            earlier.append(&mut samples);
            samples = earlier;
            crate::status("busy, combined pending speech");
        } else {
            crate::status("pending speech exceeded 30 s, keeping the latest utterance");
        }
    }
    *queued = Some((samples, end, at));
}

async fn run(
    mut input: mpsc::Receiver<Vec<i16>>,
    mut output: impl AsyncWriteExt + Unpin,
    stt: &Stt<'_>,
    reasoning: &Reasoner<'_, '_>,
    tts: &Speech<'_, '_>,
    vad: VoiceActivity,
    timing: Timing,
) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let mut turn = Utterance::new(timing.pre_roll_ms, timing.end_silence_ms);
    let policy = InterruptPolicy::new(stt.language);
    let mut last_voice = Instant::now();
    let mut input_samples = 0_u64;
    let mut last_voice_sample = 0;
    let mut reply_from = (last_voice, last_voice_sample);
    let mut queued = None;
    let mut finished = false;
    let mut job: Option<Job<'_>> = None;
    let mut response: Option<Response> = None;
    let presentation = std::env::var_os("VOICE_PRESENTATION").is_some();
    let mut next_id = 1;
    let mut sequence = 0_u64;
    let mut conversation = reasoning.conversation();
    loop {
        if job.is_none() {
            if let Some((samples, voice_end, end_sample)) = queued.take() {
                if presentation && response.is_none() {
                    control(&mut output, json!({"type":"processing"})).await?;
                }
                reply_from = (voice_end, end_sample);
                let turn_dir = tempfile::tempdir_in(scratch.path())?;
                job = Some(Box::pin(async move { recognize(stt, &turn_dir.path().join("input.wav"), samples, timing.timeouts.transcription).await }));
            } else if finished && response.is_none() {
                reasoning.finish().await?;
                tts.finish().await?;
                return packet(&mut output, 2, br#"{"type":"end"}"#).await;
            }
        }
        let due = response.as_ref().filter(|response| !response.paused).map(|response| response.due);
        tokio::select! {
            sample = input.recv(), if !finished => {
                if let Some(samples) = sample {
                    input_samples += samples.len() as u64;
                    let active = vad.detects(&samples);
                    if active {
                        last_voice = Instant::now();
                        last_voice_sample = input_samples;

                        if turn.is_empty(){crate::status("speech detected");}
                        if turn.is_empty() && job.is_none() {
                            if let Some(response) = response.as_mut().filter(|response| !response.paused) {
                                control(&mut output, json!({"type":"speech_candidate","id":response.id})).await?;
                                response.paused = true;
                            }
                        }
                    }
                    turn.push(samples,active);
                } else {
                    finished = true;
                }
                if let Some(samples)=turn.take_if_ready(finished) {
                    if job.is_some() && queued.is_none(){crate::status("busy, speech queued");}
                    enqueue(&mut queued,samples,last_voice,last_voice_sample);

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
                            if !policy.confirms(&text, &active.text) {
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
                            if presentation {
                                control(&mut output, json!({"type":"processing"})).await?;
                            }
                            let request = conversation.request(&text);
                            let turn_dir = tempfile::tempdir_in(scratch.path())?;
                            job = Some(Box::pin(async move {
                                make_reply(reasoning, tts, stt.language, &turn_dir.path().join("reply.wav"), request, timing.timeouts.response).await
                            }));
                        } else if presentation {
                            control(&mut output, json!({"type":"listening"})).await?;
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
                send_pcm(&mut output,sequence,Some(active.id),&active.pcm[active.offset..end]).await?;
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
                    if !finished{crate::status("listening, ready for speech");}
                }
            }
        }
    }
}

async fn control(output: &mut (impl AsyncWriteExt + Unpin), value: Value) -> Result<()> {
    packet(output, 2, &serde_json::to_vec(&value)?).await
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    #[test]
    fn pending_speech_is_bounded_and_preserves_the_latest_end() {
        let mut pending = None;
        let now = Instant::now();
        enqueue(&mut pending, vec![1, 2], now, 2);
        enqueue(&mut pending, vec![3], now, 10);
        assert_eq!(pending, Some((vec![1, 2, 3], now, 10)));
        enqueue(&mut pending, vec![4; crate::audio::MAX_TURN_SAMPLES as usize], now, 500000);
        let (audio, _, end) = pending.unwrap();
        assert_eq!(end, 500000);
        assert_eq!(audio[0], 4);
        assert_eq!(audio.len(), crate::audio::MAX_TURN_SAMPLES as usize);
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
