use super::audio::MONO;
use super::events;
use super::turn::{Turns, Verdict};
use super::{required, Result, MAX_SECONDS, SAMPLE_RATE};
use cpt_client::Cpt;
use hound::{WavReader, WavWriter};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::{sleep_until, Instant};

use cpt_client::pcm::{FRAME_MS, FRAME_SAMPLES};
const AUDIO: u8 = 1;
const CONTROL: u8 = 2;
const RESPONSE_AUDIO: u8 = 3;
const MAX_CONTROL: usize = 8192;
const SIGNAL_RMS_PCM: u64 = 200;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TranslationWindow {
    pub input_start_sample: u64,
    pub input_end_sample: u64,
    pub output_start_sample: u64,
    pub output_end_sample: u64,
    pub processing_ms: u64,
    pub output_queue_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stages: Option<TranslationStages>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TranslationStages {
    pub speech_end_sample: u64,
    pub recognition_ms: u64,
    pub text_translation_ms: Option<u64>,
    pub synthesis_ms: u64,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    Processing,
    Listening,
    Caption { seq: u64, text: String, source_window: Option<TranslationWindow>, source_text: Option<String>, response_id: Option<u64> },
    ResponseBegin { id: u64, last_voice_to_response_ms: Option<u64>, input_end_sample: Option<u64> },
    SpeechCandidate { id: u64 },
    SpeechDecision { id: u64, verdict: Verdict },
    Usage { seconds: f64 },
    ResponseEnd { id: u64 },
    End,
}

pub(super) enum Source<'a> {
    Recording { path: &'a Path, cpt: &'a str, event: Option<&'a str> },
    Device { cpt: &'a str, event: &'a str, play: bool },
}

// Local stages start concurrently. Allow the child time to load its settings and
// relay readiness. After input ends, allow time for the active and queued turns.
// Audio and captions renew this allowance while buffered translations drain.
fn local_timeouts(mode: &str, stages: &Value) -> Result<(Duration, Duration)> {
    use super::{cascade::cascade_timeouts, workers::Worker};
    let tts = Worker::new(&stages["tts"])?;
    let (other, processing) = if mode == "cascade" {
        let timeouts = cascade_timeouts(stages)?;
        (Some(Worker::new(&stages["reasoning"])?), timeouts.transcription + timeouts.response)
    } else {
        (stages.get("translator").map(Worker::new).transpose()?, super::translation_live::processing_timeout_setting(stages)?)
    };
    let startup = tts.startup_budget().max(other.as_ref().map_or(Duration::ZERO, Worker::startup_budget));
    Ok((startup + Duration::from_secs(2), processing * 2 + Duration::from_secs(10)))
}

pub(super) fn run(mode: &str, settings: &Value, source: Source<'_>, provider: &str, output_path: Option<&Path>) -> Result<Value> {
    let config = &settings["streams"][provider];
    let mut startup_timeout = super::workers::timeout_seconds(config, "startup_timeout_seconds", 12, 120)?;
    let mut drain_timeout = Duration::ZERO;
    if !config["modes"].as_array().is_some_and(|modes| modes.iter().any(|value| value.as_str() == Some(mode))) {
        return Err("stream worker does not declare this mode".into());
    }
    let cascade_profile = config.get("cascade_profile").map(|_| required(config, "cascade_profile")).transpose()?;
    let translation_profile = config.get("translation_profile").map(|_| required(config, "translation_profile")).transpose()?;
    let local_worker = match (cascade_profile, translation_profile, mode) {
        (Some(profile), None, "cascade") => Some(("cascade-worker", profile)),
        (None, Some(profile), "translation") => Some(("translation-worker", profile)),
        (None, None, _) => None,
        _ => return Err("local worker profile does not match the stream mode".into()),
    };
    let language = required(config, "language")?;
    let (model, stage_models) = if let Some((_, profile)) = local_worker {
        let stages = &settings[mode][profile];
        let (startup, drain) = local_timeouts(mode, stages)?;
        startup_timeout = startup_timeout.max(startup);
        drain_timeout = drain;
        let stt = &settings["providers"][required(stages, "stt")?];
        if required(stt, "language")? != language {
            return Err("stream language must match its local STT provider".into());
        }
        let model = required(stt, "model")?;
        (
            model,
            Some(json!({
                "stt": model, "tts": required(&stages["tts"], "model")?,
                "reasoning": stages["reasoning"]["model"].as_str(),
            "translation": stages["translator"]["model"].as_str(),
            })),
        )
    } else {
        (required(config, "model")?, None)
    };
    let cpt = match source {
        Source::Recording { cpt, .. } | Source::Device { cpt, .. } => cpt,
    };
    let target = match mode {
        "translation" => required(config, "target_language")?,
        "cascade" | "duplex" => "",
        _ => return Err("invalid stream mode".into()),
    };
    let destination = config.get("destination").map(|_| required(config, "destination")).transpose()?;
    if local_worker.is_some() && destination.is_some() {
        return Err("internal stream workers are local".into());
    }

    let permit = match source {
        Source::Recording { path, event, .. } => match (event, destination) {
            (Some(event), Some(host)) => Some(ExternalPermit { cpt, event, host, path: Some(path) }),
            (None, None) => None,
            _ => return Err("external replay requires --event and a configured destination".into()),
        },
        Source::Device { cpt, event, .. } => destination.map(|host| ExternalPermit { cpt, event, host, path: None }),
    };
    let selected_track = match config.get("input_track") {
        None => None,
        Some(value) => match value.as_str() {
            Some(track @ ("microphone" | "loopback")) => Some(track),
            _ => return Err("input_track must be microphone or loopback".into()),
        },
    };
    let mut native_mic = false;
    let mut metered = false;
    let mut live_end = None;
    let (wav, device, deadline) = match source {
        Source::Recording { path: input, .. } => {
            let wav = WavReader::open(input)?;
            if wav.spec() != MONO || !(1..=SAMPLE_RATE * MAX_SECONDS).contains(&wav.duration()) {
                return Err("expected nonempty 16 kHz mono PCM16 WAV of at most two hours".into());
            }
            let timeout = Duration::from_millis(u64::from(wav.duration()).div_ceil(16)) + Duration::from_secs(10);
            (Some(wav), None, timeout)
        }
        Source::Device { cpt, event, play } => {
            if config["live"].as_bool() != Some(true) {
                return Err("stream worker profile requires live = true to receive device audio".into());
            }
            let checked_at = Instant::now();
            let info = Cpt::new(cpt)
                .call_bounded(&["capture-audio", "check-stream", event, "--track", selected_track.unwrap_or("auto")], "cpt.capture-audio/1", 65536)?
                .value;
            if info["event"] != event || info["authorized"] != true {
                return Err("invalid audio stream grant".into());
            }
            let seconds = info["remaining_seconds"].as_u64().filter(|v| (1..=43200).contains(v)).ok_or("invalid live duration")?;
            if play && info["playback_granted"] != true {
                return Err("this event does not have an audio playback grant".into());
            }
            native_mic = info["stream_input"] == "cpal";
            let output = if play { info["playback_backend"].as_str().unwrap_or("unknown") } else { "off" };
            metered = events::enabled() && output == "cpal";
            events::meter(metered);
            let tail = info["stream_tail_seconds"].as_u64().unwrap_or(2);
            let capture_seconds = seconds.saturating_sub(tail);
            live_end = Some(checked_at + Duration::from_secs(capture_seconds));
            super::status(&format!(
                "input {} / {} · playback {} · capture {} s remaining, grant {} s",
                info["stream_input"].as_str().unwrap_or("unknown"),
                selected_track.unwrap_or(if native_mic { "microphone" } else { "stereo left" }),
                output,
                capture_seconds,
                seconds
            ));
            (None, Some((cpt, event, play)), Duration::from_secs(seconds + 10))
        }
    };
    let input_track = selected_track.or_else(|| native_mic.then_some("microphone"));
    super::status("starting worker");
    let session = tempfile::Builder::new().prefix("voice-").tempdir()?;
    let id = session.path().file_name().and_then(|name| name.to_str()).ok_or("invalid session ID")?;
    let mut artifact = output_path.map(|path| tempfile::NamedTempFile::new_in(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)).transpose()?;
    let sink = artifact.as_mut().map(|file| WavWriter::new(BufWriter::new(file.as_file_mut()), MONO)).transpose()?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let ((input_frames, input_samples, input_pcm_sha256, input_end_ms), output, worker_ready_ms, playback) = runtime.block_on(async {
        let authorized = if let Some(permit) = &permit { Some(permit.check(true, None).await?) } else { None };
        let run_session = async {
            let mut worker = if let Some((worker_type, profile)) = local_worker {
                let mut worker = Command::new(std::env::current_exe()?);
                worker.args([worker_type, cpt, profile]);
                worker.env_remove("VOICE_LIVE_STATUS");
                worker.env_remove("VOICE_PRESENTATION");
                if events::enabled() {
                    worker.env("VOICE_PRESENTATION", "1");
                }
                if super::STATUS.get() == Some(&true) {
                    worker.env("VOICE_LIVE_STATUS", "1");
                }
                if mode == "translation" {
                    worker.arg(target);
                }
                worker
            } else {
                let mut worker = super::worker(Cpt::path_setting(config, "command")?, &super::worker_env(config)?);
                worker.args(["cpt.voice-stream/1", id, mode, model, language, target]);
                worker
            };
            worker.env_remove("CPT_VOICE_DESTINATION");
            if let Some(host) = destination {
                worker.env("CPT_VOICE_DESTINATION", host);
            }
            let launching = Instant::now();
            let mut child = worker
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(if local_worker.is_some() { Stdio::inherit() } else { Stdio::null() })
                .kill_on_drop(true)
                .spawn()?;
            let mut stdin = child.stdin.take().ok_or("missing stream stdin")?;
            let mut stdout = child.stdout.take().ok_or("missing stream stdout")?;
            let worker_ready_ms = if local_worker.is_some() || config["await_ready"].as_bool() == Some(true) {
                tokio::time::timeout(startup_timeout, async {
                    let kind = stdout.read_u8().await.map_err(|_| "voice worker exited before confirming readiness")?;
                    let size = stdout.read_u32_le().await? as usize;
                    let mut body = [0; 256];
                    if kind != CONTROL || !(1..=body.len()).contains(&size) {
                        return Err("invalid voice worker readiness packet".into());
                    }
                    stdout.read_exact(&mut body[..size]).await?;
                    let ready: Value = serde_json::from_slice(&body[..size])?;
                    match ready["type"].as_str() {
                        Some("ready") => {}
                        Some("startup_error") if ready["code"] == "missing_credentials" => {
                            return Err("voice worker startup failed: provider credentials unavailable".into());
                        }
                        _ => return Err("voice worker did not confirm readiness".into()),
                    }
                    Ok::<_, Box<dyn std::error::Error>>(())
                })
                .await
                .map_err(|_| "voice worker readiness timed out")??;
                Some(launching.elapsed().as_millis())
            } else {
                None
            };

            let mut player = if let Some((cpt, event, true)) = device {
                let mut command = Cpt::new(cpt).async_command(&["capture-audio", if metered { "play-metered" } else { "play-controlled" }, event]);
                if let Some(authorization) = &authorized {
                    authorization.bind(&mut command);
                }
                Some(command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?)
            } else {
                None
            };
            let report_pipe = player.as_mut().and_then(|child| child.stdout.take());
            let mut speaker = player.as_mut().and_then(|child| child.stdin.take());
            let started = Instant::now();

            let input_done = tokio::sync::Notify::new();
            let send = async {
                let ((seq, sent_samples), digest) = if let Some(wav) = wav {
                    let mut sent_samples = 0;
                    let mut hash = Sha256::new();
                    let mut samples = wav.into_samples::<i16>();
                    let mut pcm = [0_u8; FRAME_SAMPLES * 2];
                    let mut seq = 0;
                    loop {
                        let mut length = 0;
                        for sample in samples.by_ref().take(FRAME_SAMPLES) {
                            pcm[length..length + 2].copy_from_slice(&sample?.to_le_bytes());
                            length += 2;
                        }
                        if length == 0 {
                            break;
                        }
                        let due = started + Duration::from_millis(seq * FRAME_MS);
                        sleep_until(due).await;
                        if Instant::now().duration_since(due) > Duration::from_millis(500) {
                            return Err("input stream fell more than 500 ms behind".into());
                        }
                        if seq == 0 {
                            events::state("listening");
                        }
                        send_audio(&mut stdin, seq, &pcm[..length]).await?;
                        hash.update(&pcm[..length]);
                        sent_samples += (length / 2) as u64;
                        seq += 1;
                    }
                    ((seq, sent_samples), Some(format!("{:x}", hash.finalize())))
                } else {
                    if let (Some(permit), Some(authorized)) = (&permit, &authorized) {
                        permit.recheck(authorized).await?;
                    }
                    let (cpt, event, _) = device.ok_or("missing capture source")?;
                    (send_device(&mut stdin, cpt, event, destination, input_track, authorized.as_ref()).await?, None)
                };
                input_done.notify_one();
                let input_end_ms = started.elapsed().as_millis() as u64;
                stdin.write_u8(CONTROL).await?;
                stdin.write_u32_le(14).await?;
                stdin.write_all(br#"{"type":"end"}"#).await?;
                stdin.shutdown().await?;
                drop(stdin);
                Ok::<_, Box<dyn std::error::Error>>((seq, sent_samples, digest, input_end_ms))
            };
            let last_output = std::cell::Cell::new(started);
            let progress = &last_output;
            let session = async move {
                // Poll both directions concurrently so neither pipe can deadlock the other.
                let send = async { tokio::time::timeout(deadline, send).await.map_err(|_| "stream worker exceeded session deadline")? };
                let paired =
                    join_streams(send, receive(stdout, started, mode, sink, &mut speaker, progress, if device.is_some() { 43200 } else { MAX_SECONDS }))
                        .await?;
                if !child.wait().await?.success() {
                    return Err("stream worker exited unsuccessfully".into());
                }
                if let Some(mut pipe) = speaker.take() {
                    pipe.write_all(&u16::MAX.to_le_bytes()).await?;
                    drop(pipe);
                }
                Ok::<_, Box<dyn std::error::Error>>(paired)
            };
            let session = async {
                let Some(player) = &mut player else {
                    return session.await;
                };
                let result = tokio::select! {
                    biased;
                    result = session => result,
                    status = player.wait() => {
                        status?;
                        Err("CPT playback exited before the voice session finished".into())
                    }
                };
                if result.is_err() {
                    // An unframed EOF makes CPT stop and reap its playback backend.
                    let _ = tokio::time::timeout(Duration::from_secs(2), player.wait()).await;
                    return result;
                }
                if !player.wait().await?.success() {
                    return Err("CPT playback failed or its authorization ended".into());
                }
                result
            };
            // Drain the report concurrently, under the same deadline as the worker.
            let report = async {
                let Some(pipe) = report_pipe else { return Ok(None) };
                let mut bytes = Vec::new();
                let mut reader = tokio::io::BufReader::new(pipe);
                if metered {
                    use tokio::io::AsyncBufReadExt;
                    while reader.fill_buf().await?.first() == Some(&b'@') {
                        let mut line = String::new();
                        (&mut reader).take(128).read_line(&mut line).await?;
                        if !line.ends_with('\n') {
                            return Err("oversized playback meter".into());
                        }
                        events::level(&line[1..])?;
                    }
                }
                reader.take(16385).read_to_end(&mut bytes).await?;
                playback_report(&bytes)
            };
            let session = join_streams(session, report);
            // Keep the original input deadline. Only local workers get a renewable
            // drain period, and only complete packets count as progress.
            tokio::pin!(session);
            let input_deadline = started + deadline;
            let mut until = input_deadline + drain_timeout;
            let ((sent, received), playback) = loop {
                tokio::select! {
                    result=&mut session=>break result?,
                    // An input can finish well before its grant (e.g. a file-backed
                    // device). A stuck worker must not inherit the rest of the event.
                    _=input_done.notified(), if device.is_some()=>{
                        until=until.min(Instant::now()+Duration::from_secs(10)+drain_timeout);
                        continue;
                    }
                    _=sleep_until(until)=>{}
                }
                let next = last_output.get() + drain_timeout;
                if drain_timeout.is_zero() || next <= until {
                    return Err("stream worker exceeded session deadline".into());
                }
                until = next;
            };
            if received.last_window_input_end.is_some_and(|end| end > sent.1) {
                return Err("translation window exceeds the received input audio".into());
            }
            if received.max_response_end > sent.1 {
                return Err("response timing exceeds the received input audio".into());
            }
            Ok::<_, Box<dyn std::error::Error>>((sent, received, worker_ready_ms, playback))
        };
        let run_session = async {
            tokio::select! {
                result=run_session=>result,
                _=capture_warnings(live_end)=>unreachable!(),
            }
        };
        if let (Some(permit), Some(authorized)) = (&permit, &authorized) {
            let outcome = tokio::select! {
                biased;
                revoked = permit.watch(authorized) => revoked,
                completed = run_session => {
                    // Keep failures inside this branch until end-io has run.
                    match completed {
                        Ok(value)=>permit.recheck(authorized).await.map(|()|value),
                        Err(error)=>Err(error),
                    }
                }
            };
            let ended = permit.end(authorized).await;
            match (outcome, ended) {
                (Err(error), Err(end)) => Err(format!("{error}; cleanup failed: {end}").into()),
                (outcome, end) => {
                    end?;
                    outcome
                }
            }
        } else {
            run_session.await
        }
    })?;
    if let (Some(file), Some(path)) = (artifact, output_path) {
        file.persist_noclobber(path)?;
    }
    super::status("finished");
    Ok(json!({
        "schema": "cpt.voice-stream-report/1",
        "session_id": id,
        "input_stream_id": if device.is_some() { input_track.unwrap_or("microphone") } else { "microphone" },
        "input_source": if device.is_some() { "cpt-capture-audio" } else { "recording" },
        "output_stream_id": if mode == "translation" { "translation" } else { "response" },
        "mode": mode,
        "provider": provider,
        "destination": destination,
        "model": model,
        "stage_models": stage_models,
        "language": language,
        "target_language": target,
        "input_frames": input_frames,
        "input_samples": input_samples,
        "input_pcm_sha256": input_pcm_sha256,
        "worker_ready_ms": worker_ready_ms,
        "provider_audio_seconds": output.provider_audio_seconds,
        "output_frames": output.frames,
        "output_clock": output.clock,
        "playback": playback,
        "played": device.is_some_and(|(_, _, play)| play),
        "output_pcm_sha256": output.digest,
        "first_output_ms": output.first_audio_ms,
        "first_signal_output_ms": output.first_signal_ms,
        "input_end_ms": input_end_ms,
        "signal_before_input_end": output.first_signal_ms.map(|ms| ms < input_end_ms),
        "interruption_timings": output.interruption_timings,
        "response_timings": output.response_timings,
        "captions": output.captions,
        "history": output.history,
        "interruptions": output.turns.interruptions,
        "resumptions": output.turns.resumptions,
        "dropped_frames": output.turns.dropped_frames,
    }))
}

// Only forward counters from the host, never device identifiers or arbitrary stdout.
#[derive(Serialize, Deserialize)]
struct PlaybackStats {
    backend: String,
    sample_rate: u32,
    rendered_frames: u64,
    discarded_frames: u64,
    queue_empty_transitions: u64,
    resets: u64,
    volume_percent: Option<u8>,
    nonzero_frames: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_callback_to_buffer_end_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    peak_queue_frames: Option<u64>,
}

fn playback_report(bytes: &[u8]) -> Result<Option<PlaybackStats>> {
    if bytes.len() > 16384 {
        return Err("CPT playback report exceeds 16 KiB".into());
    }
    if bytes.is_empty() {
        return Ok(None);
    }
    #[derive(Deserialize)]
    struct Report {
        playback: Option<PlaybackStats>,
    }
    let report: Report = serde_json::from_slice(bytes)?;
    if let Some(stats) = &report.playback {
        if stats.backend != "cpal"
            || stats.sample_rate == 0
            || stats.volume_percent.is_some_and(|v| v > 100)
            || stats.nonzero_frames.is_some_and(|n| n > stats.rendered_frames)
        {
            return Err("invalid CPT playback statistics".into());
        }
    }
    Ok(report.playback)
}

#[cfg(test)]
mod playback_tests {
    use super::*;
    #[test]
    fn clock_covers_twelve_hours_with_bounded_storage() {
        let mut clock = OutputClock::default();
        for bucket in 0..432000 {
            clock.mark(bucket * 100, 1600);
            assert!(clock.points.len() <= 8192);
        }
        assert_eq!(clock.points[0], [0, 0]);
        assert!(clock.points.windows(2).all(|p| p[0][0] < p[1][0] && p[0][1] < p[1][1]));
        assert!(43200000 - clock.points.last().unwrap()[0] <= clock.resolution_ms);
        assert!(!clock.truncated);
    }

    #[test]
    fn report_keeps_counters_only_and_accepts_legacy_output() {
        assert!(playback_report(br#"{"frames":20}"#).unwrap().is_none());
        assert!(playback_report(&[32; 16385]).is_err());
        let mut report = json!({"playback":{"backend":"cpal","sample_rate":48000,"rendered_frames":60,
            "discarded_frames":0,"queue_empty_transitions":1,"resets":0,"volume_percent":0,"nonzero_frames":0,"device_id":"private"}});
        let stats = playback_report(report.to_string().as_bytes()).unwrap().unwrap();
        assert_eq!(stats.nonzero_frames, Some(0));
        assert!(json!(stats).get("device_id").is_none());
        report["playback"]["nonzero_frames"] = json!(61);
        assert!(playback_report(report.to_string().as_bytes()).is_err());
    }
}

#[derive(Deserialize)]
struct AudioAuthorization {
    slot: i64,
    expires: i64,
    registration_sha256: String,
    invocation: String,
}

impl AudioAuthorization {
    fn bind(&self, command: &mut Command) {
        command.args(["--authorization", &self.slot.to_string(), &self.expires.to_string(), &self.registration_sha256, &self.invocation]);
    }
}

struct ExternalPermit<'a> {
    cpt: &'a str,
    event: &'a str,
    host: &'a str,
    path: Option<&'a Path>,
}

impl ExternalPermit<'_> {
    async fn check(&self, begin: bool, invocation: Option<&str>) -> Result<AudioAuthorization> {
        let verb = match (self.path, begin) {
            (Some(_), true) => "begin-replay",
            (Some(_), false) => "check-replay",
            (None, true) => "begin-stream",
            (None, false) => "check-stream",
        };
        let mut args = vec!["capture-audio", verb, self.event, "--to", self.host];
        if let Some(path) = self.path {
            args.extend(["--file", path.to_str().ok_or("replay path must be UTF-8")?]);
        }
        if let Some(id) = invocation {
            args.extend(["--invocation", id]);
        }
        // cpt is stopped when the check times out (the future is dropped).
        let answer = tokio::time::timeout(Duration::from_secs(1), Cpt::new(self.cpt).call_async(&args, "cpt.capture-audio/1", 64 * 1024))
            .await
            .map_err(|_| "CPT audio authorization check timed out")?;
        let response = match answer {
            Ok(answer) if answer.held => answer.value,
            other => {
                let why = other.err().map(|e| format!(": {e}")).unwrap_or_default();
                return Err(if self.path.is_some() {
                    format!("CPT refused or revoked authorization for this external replay{why}")
                } else {
                    format!("CPT refused the audio destination for this event or revoked live authorization{why}")
                }
                .into());
            }
        };
        if response["schema"] != "cpt.capture-audio/1"
            || response["event"] != self.event
            || response["destination"] != self.host
            || response["authorized"] != true
        {
            return Err("invalid CPT audio authorization response".into());
        }
        Ok(serde_json::from_value(response)?)
    }

    async fn recheck(&self, authorized: &AudioAuthorization) -> Result<()> {
        let current = self.check(false, Some(&authorized.invocation)).await?;
        if current.registration_sha256 != authorized.registration_sha256
            || current.invocation != authorized.invocation
            || (self.path.is_none() && (current.slot != authorized.slot || current.expires != authorized.expires))
        {
            return Err("CPT external audio authorization changed during the session".into());
        }
        Ok(())
    }

    async fn end(&self, authorized: &AudioAuthorization) -> Result<()> {
        let args = ["capture-audio", "end-io", authorized.invocation.as_str()];
        let answer = tokio::time::timeout(Duration::from_secs(1), Cpt::new(self.cpt).call_async(&args, "cpt.capture-audio/1", 64 * 1024))
            .await
            .map_err(|_| "CPT audio invocation end timed out")?;
        match answer {
            Ok(answer) if answer.held && answer.value["invocation"] == authorized.invocation && answer.value["status"] == "ended" => Ok(()),
            other => {
                Err(format!("CPT did not end the audio invocation: {}", other.err().map(|e| e.to_string()).unwrap_or_else(|| "invalid response".into())).into())
            }
        }
    }

    async fn watch<T>(&self, authorized: &AudioAuthorization) -> Result<T> {
        let verb = if self.path.is_some() { "check-replay" } else { "check-stream" };
        let mut command = Cpt::new(self.cpt).async_command(&["capture-audio", verb, self.event, "--to", self.host]);
        if let Some(path) = self.path {
            command.arg("--file").arg(path);
        }
        let mut child = command
            .args(["--invocation", &authorized.invocation, "--watch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdin.take().ok_or("missing authorization watch stdin")?;
        let mut output = child.stdout.take().ok_or("missing authorization watch stdout")?;
        loop {
            let check = async {
                input.write_u8(1).await?;
                output.read_u8().await
            };
            if !matches!(tokio::time::timeout(Duration::from_secs(1), check).await, Ok(Ok(1))) {
                return Err(if self.path.is_some() {
                    "CPT refused or revoked authorization for this external replay or its monitor stopped"
                } else {
                    "CPT revoked live authorization or its monitor stopped"
                }
                .into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

async fn capture_warnings(end: Option<Instant>) {
    if let Some(end) = end {
        for seconds in [300, 60, 10] {
            let at = end - Duration::from_secs(seconds);
            if at > Instant::now() {
                sleep_until(at).await;
                super::status(&format!("capture ends in {seconds} s"));
            }
        }
    }
    std::future::pending::<()>().await;
}

async fn send_audio(stdin: &mut tokio::process::ChildStdin, seq: u64, pcm: &[u8]) -> Result<()> {
    // Assemble one write so the transport never queues separate metadata packets.
    let mut frame = [0_u8; 21 + FRAME_SAMPLES * 2];
    frame[0] = AUDIO;
    frame[1..5].copy_from_slice(&((pcm.len() + 16) as u32).to_le_bytes());
    frame[5..13].copy_from_slice(&seq.to_le_bytes());
    frame[13..21].copy_from_slice(&(seq * FRAME_MS).to_le_bytes());
    frame[21..21 + pcm.len()].copy_from_slice(pcm);
    tokio::time::timeout(Duration::from_millis(500), stdin.write_all(&frame[..21 + pcm.len()]))
        .await
        .map_err(|_| "voice worker stalled while accepting PCM")??;
    Ok(())
}

async fn send_device(
    stdin: &mut tokio::process::ChildStdin,
    cpt: &str,
    event: &str,
    destination: Option<&str>,
    input_track: Option<&str>,
    authorization: Option<&AudioAuthorization>,
) -> Result<(u64, u64)> {
    let mut command = match input_track {
        Some(track) => Cpt::new(cpt).async_command(&["capture-audio", "stream-mono", event, track]),
        None => Cpt::new(cpt).async_command(&["capture-audio", "stream", event]),
    };
    if let Some(host) = destination {
        command.args(["--to", host]);
    }
    if let Some(authorization) = authorization {
        authorization.bind(&mut command);
    }
    // Closing stdout lets CPT terminate and reap its own device backend.
    let mut capture = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut stdout = capture.stdout.take().ok_or("missing device stream stdout")?;
    let mut stereo = [0_u8; FRAME_SAMPLES * 4];
    let mut mono = [0_u8; FRAME_SAMPLES * 2];
    let sample_bytes = if input_track.is_some() { 2 } else { 4 };
    let frame = &mut stereo[..FRAME_SAMPLES * sample_bytes];
    let mut seq = 0;
    let mut sent_samples = 0;
    let mut filled = 0;
    let mut stderr = capture.stderr.take().ok_or("missing device stream stderr")?;
    let read_diagnostic = async {
        let mut prefix = Vec::new();
        (&mut stderr).take(4096).read_to_end(&mut prefix).await?;
        tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
        Ok(prefix)
    };
    let relay = async {
        let mut quiet = 0u64;
        loop {
            let read = tokio::time::timeout(Duration::from_secs(6), stdout.read(&mut frame[filled..]))
                .await
                .map_err(|_| "timed out waiting for audio from the CPT device seam")??;
            filled += read;
            if read == 0 && !capture.wait().await?.success() {
                return Ok(None);
            }
            if filled == frame.len() || (read == 0 && filled != 0) {
                if !filled.is_multiple_of(sample_bytes) {
                    return Err("CPT device seam returned incomplete PCM".into());
                }
                if seq == 0 {
                    events::state("listening");
                    super::status("listening");
                }
                let pcm = if input_track.is_some() {
                    &frame[..filled]
                } else {
                    for (out, pair) in mono.as_chunks_mut::<2>().0.iter_mut().zip(frame[..filled].as_chunks::<4>().0) {
                        out.copy_from_slice(&pair[..2]);
                    }
                    &mono[..filled / 2]
                };
                if pcm.iter().all(|b| *b == 0) {
                    quiet += 1;
                    if quiet == 15000 / FRAME_MS {
                        super::status("15 s of digital silence. Check the selected input and mute setting");
                    }
                } else {
                    if quiet >= 15000 / FRAME_MS {
                        super::status("input signal restored");
                    }
                    quiet = 0;
                }
                send_audio(stdin, seq, pcm).await?;
                seq += 1;
                sent_samples += (filled / sample_bytes) as u64;
                filled = 0;
            }
            if read == 0 {
                if seq == 0 {
                    return Err("CPT device stream returned no audio".into());
                }
                return Ok(Some((seq, sent_samples)));
            }
        }
    };
    let (result, diagnostic) = join_streams(relay, read_diagnostic).await?;
    result.ok_or_else(|| device_stream_failure(&diagnostic).into())
}

fn device_stream_failure(diagnostic: &[u8]) -> &'static str {
    let text = String::from_utf8_lossy(diagnostic);
    if text.contains("audio input ended before the authorized stream finished") {
        "CPT device stream failed: audio input ended early"
    } else if text.contains("capture authorization expired or was revoked") {
        "CPT device stream failed: capture authorization expired or was revoked"
    } else if text.contains("CPAL input queue overflow") {
        "CPT device stream failed: CPAL input queue overflow"
    } else if text.contains("CPAL input device failed") || text.contains("CPAL input stalled") {
        "CPT device stream failed: check the selected CPAL input and microphone permission"
    } else if text.contains("select CPAL inputs") || text.contains("no loopback selected") {
        "CPT device stream failed: run cpt capture-audio inputs and select <event> --stream <mic> [<loopback>]"
    } else if text.contains("CPAL output consumer stalled") {
        "CPT device stream failed: the downstream audio consumer stalled"
    } else if text.contains("audio stream exceeded its time limit") {
        "CPT device stream failed: audio input timed out"
    } else {
        "CPT device stream failed or its authorization ended"
    }
}

pub(super) async fn join_streams<A, B>(
    send: impl std::future::Future<Output = Result<A>>,
    receive: impl std::future::Future<Output = Result<B>>,
) -> Result<(A, B)> {
    let mut send = std::pin::pin!(send);
    let mut receive = std::pin::pin!(receive);
    let mut sent = None;
    let mut received = None;
    std::future::poll_fn(|cx| {
        if sent.is_none() {
            if let std::task::Poll::Ready(value) = send.as_mut().poll(cx) {
                sent = Some(value?);
            }
        }
        if received.is_none() {
            if let std::task::Poll::Ready(value) = receive.as_mut().poll(cx) {
                received = Some(value?);
            }
        }
        if sent.is_some() && received.is_some() {
            return std::task::Poll::Ready(Ok((sent.take().unwrap(), received.take().unwrap())));
        }
        std::task::Poll::Pending
    })
    .await
}

#[derive(Default, Serialize)]
struct OutputClock {
    // Each point records a 100 ms host-time bucket and its first WAV sample.
    points: Vec<[u64; 2]>,
    truncated: bool,
    resolution_ms: u64,
    samples: u64,
}

impl OutputClock {
    fn mark(&mut self, elapsed_ms: u64, samples: u64) {
        self.resolution_ms = self.resolution_ms.max(100);
        if self.points.len() == 8192 {
            // Coarsen the whole range, retaining the first actual timestamp
            // in each bucket. Keep room for the rest of the session.
            self.resolution_ms *= 2;
            self.points.dedup_by_key(|point| point[0] / self.resolution_ms);
        }
        if self.points.last().is_none_or(|p| p[0] / self.resolution_ms != elapsed_ms / self.resolution_ms) {
            self.points.push([elapsed_ms / 100 * 100, self.samples]);
        }
        self.samples += samples;
    }
}

// Retain the recent tail, bounding both row count and caption wire bytes.
// Validation and totals continue across evictions.
struct History<T> {
    rows: VecDeque<(usize, T)>,
    bytes: usize,
    omitted: u64,
}
impl<T> History<T> {
    fn new() -> Self {
        Self { rows: VecDeque::new(), bytes: 0, omitted: 0 }
    }
    fn push(&mut self, item: T, size: usize) {
        self.rows.push_back((size, item));
        self.bytes += size;
        while self.rows.len() > 4096 || self.bytes > super::MAX_RESPONSE {
            self.bytes -= self.rows.pop_front().unwrap().0;
            self.omitted += 1;
        }
    }
    fn values(self) -> Vec<T> {
        self.rows.into_iter().map(|(_, item)| item).collect()
    }
    fn summary(&self) -> Value {
        json!({"total":self.omitted+self.rows.len() as u64,"omitted":self.omitted})
    }
}

struct Output {
    history: Value,
    max_response_end: u64,
    frames: u64,
    clock: Option<OutputClock>,
    digest: String,
    first_audio_ms: Option<u64>,
    first_signal_ms: Option<u64>,
    provider_audio_seconds: Option<f64>,
    captions: Vec<Value>,
    last_window_input_end: Option<u64>,
    turns: Turns,
    interruption_timings: Vec<Value>,
    response_timings: Vec<ResponseTiming>,
}

#[derive(Serialize)]
struct ResponseTiming {
    response: u64,
    input_end_sample: Option<u64>,
    last_voice_to_response_ms: Option<u64>,
    response_begin_to_pcm_ms: Option<u64>,
    first_signal_at_ms: Option<u64>,
    last_voice_to_signal_ms: Option<u64>,
    output_start_sample: u64,
    output_end_sample: u64,
    first_signal_sample: Option<u64>,
    #[serde(skip)]
    began: Instant,
}

impl ResponseTiming {
    fn record(&mut self, received: Instant, start: Instant, signal: bool, samples: u64) {
        let elapsed = received.duration_since(self.began).as_millis() as u64;
        self.response_begin_to_pcm_ms.get_or_insert(elapsed);
        if signal && self.first_signal_at_ms.is_none() {
            self.first_signal_at_ms = Some(received.duration_since(start).as_millis() as u64);
            self.first_signal_sample = Some(self.output_end_sample);
            self.last_voice_to_signal_ms = self.last_voice_to_response_ms.and_then(|ms| ms.checked_add(elapsed));
        }
        self.output_end_sample += samples;
    }
}

async fn receive(
    mut stdout: impl AsyncReadExt + Unpin,
    start: Instant,
    mode: &str,
    mut sink: Option<WavWriter<BufWriter<&mut File>>>,
    speaker: &mut Option<tokio::process::ChildStdin>,
    last_output: &std::cell::Cell<Instant>,
    max_seconds: u32,
) -> Result<Output> {
    let cascade = mode == "cascade";
    let mut committed_samples = 0_u64;
    let mut last_window: Option<TranslationWindow> = None;
    let mut output_clock = sink.is_some().then(OutputClock::default);
    let mut turns = Turns::default();
    let mut candidate_at: Option<Instant> = None;
    let mut response_start: Option<ResponseTiming> = None;
    let mut interruption_timings = History::new();
    let mut response_timings = History::new();
    let mut wire_sequence = 0;
    let mut hash = Sha256::new();
    let mut frames = 0;
    let mut ended = false;
    let mut first_audio_ms = None;
    let mut first_signal_ms = None;
    let mut provider_audio_seconds = None;
    let mut captions = History::new();
    let mut max_response_end = 0;
    let mut last_caption = None;
    let mut body = [0; MAX_CONTROL];
    let mut kind = [0];
    while stdout.read(&mut kind).await? != 0 {
        if ended {
            return Err("worker sent data after end".into());
        }
        let length = stdout.read_u32_le().await? as usize;
        if length == 0 || length > body.len() {
            return Err("invalid stream packet length".into());
        }
        stdout.read_exact(&mut body[..length]).await?;
        last_output.set(Instant::now());
        match kind[0] {
            AUDIO | RESPONSE_AUDIO => {
                let tagged = kind[0] == RESPONSE_AUDIO;
                let header = if tagged { 24 } else { 16 };
                if tagged != cascade || !(header + 2..=header + FRAME_SAMPLES * 2).contains(&length) || !length.is_multiple_of(2) {
                    return Err("invalid audio packet for stream mode".into());
                }
                let seq = u64::from_le_bytes(body[..8].try_into()?);
                let clock = u64::from_le_bytes(body[8..16].try_into()?);
                if seq != wire_sequence || clock != seq * FRAME_MS || seq >= u64::from(max_seconds) * 1000 / FRAME_MS {
                    return Err("invalid output sequence or sample clock".into());
                }
                if wire_sequence == 0 && !tagged {
                    super::status("receiving audio");
                }
                wire_sequence += 1;
                let pcm = &body[header..length];
                if !tagged || turns.forward(u64::from_le_bytes(body[16..24].try_into()?), pcm)? {
                    let received = Instant::now();
                    let signal = has_signal(pcm);
                    first_audio_ms.get_or_insert_with(|| start.elapsed().as_millis() as u64);
                    if first_signal_ms.is_none() && signal {
                        first_signal_ms = Some(start.elapsed().as_millis() as u64);
                    }
                    if let Some(clock) = &mut output_clock {
                        clock.mark(start.elapsed().as_millis() as u64, (pcm.len() / 2) as u64);
                    }
                    record(&mut hash, &mut sink, speaker, pcm).await?;
                    frames += 1;
                    committed_samples += (pcm.len() / 2) as u64;
                    if let Some(timing) = &mut response_start {
                        timing.record(received, start, signal, (pcm.len() / 2) as u64);
                    }
                }
            }
            CONTROL => match serde_json::from_slice::<Event>(&body[..length])? {
                Event::Caption { seq, text, source_window, source_text, response_id } => {
                    let mut caption = json!({"seq": seq, "text": text});
                    if let Some(response_id) = response_id {
                        if !cascade {
                            return Err("response ID on caption requires cascade mode".into());
                        }
                        if !turns.accepts_caption(response_id)? {
                            continue;
                        }
                        caption["response_id"] = json!(response_id);
                    }
                    if last_caption.is_some_and(|last| seq <= last) || text.trim().is_empty() {
                        return Err("invalid caption sequence or text".into());
                    }
                    last_caption = Some(seq);
                    if let Some(window) = source_window {
                        if mode != "translation"
                            || window.input_end_sample <= window.input_start_sample
                            || window.input_end_sample > u64::from(SAMPLE_RATE) * u64::from(max_seconds)
                            || window.output_start_sample != committed_samples
                            || window.output_end_sample <= window.output_start_sample
                            || window.stages.as_ref().is_some_and(|stages| {
                                stages.speech_end_sample <= window.input_start_sample || stages.speech_end_sample > window.input_end_sample
                            })
                            || last_window.as_ref().is_some_and(|previous| {
                                previous.input_end_sample > window.input_start_sample || previous.output_end_sample != window.output_start_sample
                            })
                        {
                            return Err("invalid translation window timing".into());
                        }
                        caption["source_window"] = serde_json::to_value(&window)?;
                        caption["received_at_ms"] = json!(start.elapsed().as_millis());
                        last_window = Some(window);
                    }
                    if let Some(source) = source_text {
                        if caption.get("source_window").is_none() || source.len() > 2048 {
                            return Err("invalid translation source transcript".into());
                        }
                        caption["source_text"] = json!(source);
                    }
                    captions.push(caption, length);
                }
                Event::Processing if cascade => events::state("thinking"),
                Event::Listening if cascade => events::state("listening"),
                Event::ResponseBegin { id, last_voice_to_response_ms, input_end_sample } if cascade => {
                    turns.begin(id)?;
                    events::state("responding");
                    super::status("responding");
                    max_response_end = max_response_end.max(input_end_sample.unwrap_or(0));
                    if input_end_sample.is_some_and(|sample| sample == 0 || sample > u64::from(SAMPLE_RATE) * u64::from(max_seconds)) {
                        return Err("invalid response input sample".into());
                    }
                    response_start = Some(ResponseTiming {
                        response: id,
                        input_end_sample,
                        last_voice_to_response_ms,
                        response_begin_to_pcm_ms: None,
                        first_signal_at_ms: None,
                        last_voice_to_signal_ms: None,
                        output_start_sample: committed_samples,
                        output_end_sample: committed_samples,
                        first_signal_sample: None,
                        began: Instant::now(),
                    });
                }
                Event::SpeechCandidate { id } if cascade => {
                    super::status("checking interruption");
                    turns.pause(id)?;
                    events::state("checking");
                    candidate_at = Some(Instant::now());
                }
                Event::SpeechDecision { id, verdict } if cascade => {
                    let cancel = matches!(&verdict, Verdict::Cancel);
                    let resumed = turns.decide(id, verdict)?;
                    events::state(if cancel { "interrupted" } else { "responding" });
                    super::status(if cancel { "response cancelled" } else { "response resumed" });
                    let candidate = candidate_at.take().ok_or("missing interruption candidate time")?;
                    let decided = Instant::now();
                    let mut stop_packet_ms = None;
                    if cancel {
                        finish_response_captions(&mut captions, id, "cancelled");
                        if let Some(timing) = response_start.take().filter(|timing| timing.response_begin_to_pcm_ms.is_some()) {
                            response_timings.push(timing, 0);
                        }
                        if speaker.is_some() {
                            write_playback(speaker, &[]).await?;
                            stop_packet_ms = Some(decided.elapsed().as_millis());
                        }
                    }
                    interruption_timings.push(
                        json!({
                            "response":id,
                            "decision": if cancel { "cancel" } else { "resume" },
                            "candidate_at_ms": candidate.duration_since(start).as_millis(),
                            "decision_at_ms": decided.duration_since(start).as_millis(),
                            "candidate_to_decision_ms": decided.duration_since(candidate).as_millis(),
                            "decision_to_playback_pipe_ms": stop_packet_ms,
                        }),
                        0,
                    );
                    for pcm in resumed {
                        let received = Instant::now();
                        let signal = has_signal(&pcm);
                        first_audio_ms.get_or_insert_with(|| start.elapsed().as_millis() as u64);
                        if first_signal_ms.is_none() && signal {
                            first_signal_ms = Some(start.elapsed().as_millis() as u64);
                        }
                        if let Some(clock) = &mut output_clock {
                            clock.mark(start.elapsed().as_millis() as u64, (pcm.len() / 2) as u64);
                        }
                        record(&mut hash, &mut sink, speaker, &pcm).await?;
                        frames += 1;
                        committed_samples += (pcm.len() / 2) as u64;
                        if let Some(timing) = &mut response_start {
                            timing.record(received, start, signal, (pcm.len() / 2) as u64);
                        }
                    }
                }
                Event::Usage { seconds } => {
                    if provider_audio_seconds.is_some() || !seconds.is_finite() || seconds < 0.0 {
                        return Err("invalid final provider audio usage".into());
                    }
                    provider_audio_seconds = Some(seconds);
                }
                Event::ResponseEnd { id } if cascade => {
                    super::status("response ended");
                    turns.finish(id)?;
                    events::state("listening");
                    finish_response_captions(&mut captions, id, "completed");
                    if let Some(timing) = response_start.take().filter(|timing| timing.response_begin_to_pcm_ms.is_some()) {
                        response_timings.push(timing, 0);
                    }
                }
                Event::End => {
                    turns.drain()?;
                    ended = true;
                }
                _ => return Err("turn control is only supported in cascade mode".into()),
            },
            _ => return Err("unsupported worker packet".into()),
        }
    }
    if !ended {
        return Err("worker closed without end".into());
    }
    if last_window.as_ref().is_some_and(|window| window.output_end_sample != committed_samples) {
        return Err("translation window does not match the emitted audio".into());
    }
    if let Some(sink) = sink {
        sink.finalize()?;
    }
    Ok(Output {
        frames,
        clock: output_clock,
        digest: format!("{:x}", hash.finalize()),
        first_audio_ms,
        first_signal_ms,
        provider_audio_seconds,
        history: json!({"captions":captions.summary(),"response_timings":response_timings.summary(),"interruption_timings":interruption_timings.summary()}),
        max_response_end,
        captions: captions.values(),
        last_window_input_end: last_window.map(|window| window.input_end_sample),
        turns,
        interruption_timings: interruption_timings.values(),
        response_timings: response_timings.values(),
    })
}

fn finish_response_captions(captions: &mut History<Value>, response_id: u64, status: &str) {
    for (_, caption) in captions
        .rows
        .iter_mut()
        .rev()
        .take_while(|(_, caption)| caption["response_id"].as_u64().is_none_or(|id| id >= response_id))
        .filter(|(_, caption)| caption["response_id"] == response_id)
    {
        caption["response_status"] = json!(status);
    }
}

fn has_signal(pcm: &[u8]) -> bool {
    let samples = pcm.as_chunks::<2>().0;
    let energy = samples.iter().map(|sample| u64::from(i16::from_le_bytes(*sample).unsigned_abs()).pow(2)).sum::<u64>();
    energy >= SIGNAL_RMS_PCM.pow(2) * samples.len() as u64
}

async fn record(
    hash: &mut Sha256,
    sink: &mut Option<WavWriter<BufWriter<&mut File>>>,
    speaker: &mut Option<tokio::process::ChildStdin>,
    pcm: &[u8],
) -> Result<()> {
    hash.update(pcm);
    write_playback(speaker, pcm).await?;
    events::pcm(pcm);
    if let Some(sink) = sink {
        let mut samples = sink.get_i16_writer((pcm.len() / 2) as u32);
        for raw in pcm.as_chunks::<2>().0 {
            samples.write_sample(i16::from_le_bytes(*raw));
        }
        samples.flush()?;
    }
    Ok(())
}

async fn write_playback(speaker: &mut Option<tokio::process::ChildStdin>, pcm: &[u8]) -> Result<()> {
    if let Some(speaker) = speaker {
        let mut frame = [0; 642];
        frame[..2].copy_from_slice(&(pcm.len() as u16).to_le_bytes());
        frame[2..2 + pcm.len()].copy_from_slice(pcm);
        tokio::time::timeout(Duration::from_millis(500), speaker.write_all(&frame[..2 + pcm.len()])).await.map_err(|_| "CPT playback stalled")??;
    }
    Ok(())
}
