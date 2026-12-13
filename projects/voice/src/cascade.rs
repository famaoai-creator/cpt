use super::text_worker::{structured_worker_error, PersistentTextWorker};
use super::{meeting, required, stream::join_streams, validate, Result, Stt, SAMPLE_RATE};
use cpt_client::Cpt;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::BufWriter;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

pub(super) const MAX_TURN_SAMPLES: u32 = SAMPLE_RATE * 30;
const MAX_TURNS: usize = 64;
const MAX_TEXT: usize = 32 * 1024;
pub(super) const MONO: WavSpec = WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: SampleFormat::Int };

pub(super) fn timeout_seconds(config: &Value, key: &str, default: u64, maximum: u64) -> Result<Duration> {
    let seconds = match config.get(key) {
        None => default,
        Some(value) => value.as_u64().filter(|seconds| (1..=maximum).contains(seconds)).ok_or(format!("{key} must be between 1 and {maximum} seconds"))?,
    };
    Ok(Duration::from_secs(seconds))
}

pub(super) fn timeout_message(action: &str, timeout: Duration) -> String {
    let seconds = timeout.as_secs();
    format!("{action} timed out after {seconds} second{}", if seconds == 1 { "" } else { "s" })
}

#[derive(Clone, Copy)]
pub(super) struct CascadeTimeouts {
    pub(super) response: Duration,
    pub(super) transcription: Duration,
}

pub(super) fn response_timeout_setting(config: &Value) -> Result<Duration> {
    timeout_seconds(config, "response_timeout_seconds", 30, 300)
}

pub(super) fn transcription_timeout_setting(config: &Value) -> Result<Duration> {
    timeout_seconds(config, "transcription_timeout_seconds", 6, 120)
}

pub(super) fn cascade_timeouts(config: &Value) -> Result<CascadeTimeouts> {
    Ok(CascadeTimeouts { response: response_timeout_setting(config)?, transcription: transcription_timeout_setting(config)? })
}

pub(super) struct Worker<'a> {
    command: &'a str,
    model: &'a str,
    history_turns: usize,
    persistent: bool,
    startup_timeout: Duration,
    env: Vec<String>,
}

impl<'a> Worker<'a> {
    pub(super) fn new(config: &'a Value) -> Result<Self> {
        Ok(Self {
            command: Cpt::path_setting(config, "command")?,
            model: required(config, "model")?,
            history_turns: config
                .get("history_turns")
                .map(|value| value.as_u64().filter(|count| *count <= 16).ok_or("history_turns must be an integer from 0 to 16"))
                .transpose()?
                .unwrap_or(0) as usize,
            persistent: config.get("persistent").map_or(Some(false), Value::as_bool).ok_or("persistent must be boolean")?,
            startup_timeout: timeout_seconds(config, "startup_timeout_seconds", 30, 300)?,
            env: super::worker_env(config)?,
        })
    }

    pub(super) fn startup_budget(&self) -> Duration {
        if self.persistent {
            self.startup_timeout
        } else {
            Duration::ZERO
        }
    }

    pub(super) async fn start_persistent(&self, abi: &str, extra_args: &[&str], kind: &str) -> Result<Option<PersistentTextWorker>> {
        if !self.persistent {
            return Ok(None);
        }
        let mut args = Vec::with_capacity(extra_args.len() + 2);
        args.push(abi);
        args.push(self.model);
        args.extend_from_slice(extra_args);
        let worker = tokio::time::timeout(self.startup_timeout, PersistentTextWorker::start(self.command, &args, &self.env))
            .await
            .map_err(|_| timeout_message(&format!("persistent {kind} startup"), self.startup_timeout))??;
        Ok(Some(worker))
    }

    pub(super) async fn reasoner(&self, language: &str) -> Result<Reasoner<'_, 'a>> {
        let persistent = self.start_persistent("cpt.voice-reason-stream/1", &[language], "reasoner").await?;
        Ok(Reasoner { worker: self, persistent: Mutex::new(persistent) })
    }

    pub(super) async fn translator(&self, source: &str, target: &str) -> Result<Option<PersistentTextWorker>> {
        self.start_persistent("cpt.voice-text-translate-stream/1", &[source, target], "translator").await
    }

    pub(super) async fn speech(&self, language: &str) -> Result<Speech<'_, 'a>> {
        let persistent = self.start_persistent("cpt.voice-tts-stream/1", &[language], "TTS").await?;
        Ok(Speech { worker: self, persistent: Mutex::new(persistent) })
    }

    pub(super) fn conversation(&self) -> Conversation {
        Conversation { limit: self.history_turns, utterances: VecDeque::new() }
    }

    pub(super) async fn call(&self, abi: &str, language: &str, text: &str, args: &[&OsStr]) -> Result<Vec<u8>> {
        self.call_json(abi, language, json!({"text": text}), args).await
    }

    async fn call_json(&self, abi: &str, language: &str, input: Value, args: &[&OsStr]) -> Result<Vec<u8>> {
        if input["text"].as_str().is_none_or(|text| text.len() > MAX_TEXT) {
            return Err("turn text exceeded 32 KiB".into());
        }
        let mut command = super::worker(self.command, &self.env);
        command.args([abi, self.model, language]).args(args);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        let mut stdin = child.stdin.take().ok_or("missing worker stdin")?;
        let request = serde_json::to_vec(&input)?;
        let send = async move {
            let result = async {
                stdin.write_all(&request).await?;
                stdin.shutdown().await
            }
            .await;
            match result {
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                result => result,
            }?;
            Ok(())
        };
        let mut response = Vec::new();
        let stdout = child.stdout.take().ok_or("missing worker stdout")?;
        let read = async {
            stdout.take(MAX_TEXT as u64 + 1).read_to_end(&mut response).await?;
            if response.len() > MAX_TEXT {
                return Err(format!("{abi} worker output exceeded 32 KiB").into());
            }
            Ok(())
        };
        join_streams(send, read).await?;
        let failed = !child.wait().await?.success();
        if let Some(message) = structured_worker_error(&response) {
            return Err(format!("{abi} worker failed: {message}").into());
        }
        if failed {
            return Err(format!("{abi} worker failed").into());
        }
        Ok(response)
    }
}

async fn finish_persistent(persistent: &Mutex<Option<PersistentTextWorker>>) -> Result<()> {
    if let Some(worker) = persistent.lock().await.take() {
        worker.finish().await?;
    }
    Ok(())
}

pub(super) struct Reasoner<'worker, 'config> {
    worker: &'worker Worker<'config>,
    persistent: Mutex<Option<PersistentTextWorker>>,
}

impl Reasoner<'_, '_> {
    pub(super) fn conversation(&self) -> Conversation {
        self.worker.conversation()
    }

    async fn reason(&self, language: &str, request: Value) -> Result<Vec<u8>> {
        if self.worker.persistent {
            if request["text"].as_str().is_none_or(|text| text.len() > MAX_TEXT) {
                return Err("turn text exceeded 32 KiB".into());
            }
            // Current text and history can each use 32 KiB before JSON escaping.
            self.persistent.lock().await.as_mut().ok_or("reasoner is closed")?.exchange(&request, 12 * MAX_TEXT + 1024).await
        } else {
            self.worker.call_json("cpt.voice-reason/1", language, request, &[]).await
        }
    }

    pub(super) async fn finish(&self) -> Result<()> {
        finish_persistent(&self.persistent).await
    }
}

pub(super) struct Speech<'worker, 'config> {
    worker: &'worker Worker<'config>,
    persistent: Mutex<Option<PersistentTextWorker>>,
}

impl Speech<'_, '_> {
    pub(super) async fn synthesize(&self, language: &str, text: &str, output: &Path) -> Result<()> {
        if self.worker.persistent {
            let output = output.to_str().filter(|path| path.len() <= 1024).ok_or("persistent TTS output path is not UTF-8 within 1024 bytes")?;
            let response = self
                .persistent
                .lock()
                .await
                .as_mut()
                .ok_or("persistent TTS is closed")?
                .exchange(&json!({"text": text, "output": output}), 8 * MAX_TEXT + 8192)
                .await?;
            let done: Value = serde_json::from_slice(&response)?;
            if done["schema"] != "cpt.voice-tts-done/1" {
                return Err("invalid persistent TTS response".into());
            }
            Ok(())
        } else {
            self.worker.call("cpt.voice-tts/1", language, text, &[output.as_os_str()]).await?;
            Ok(())
        }
    }

    pub(super) async fn finish(&self) -> Result<()> {
        finish_persistent(&self.persistent).await
    }
}

pub(super) struct Conversation {
    limit: usize,
    utterances: VecDeque<String>,
}

impl Conversation {
    pub(super) fn request(&mut self, text: &str) -> Value {
        if self.limit == 0 {
            return json!({"text": text});
        }
        let request = json!({"text": text, "history": self.utterances});
        self.utterances.push_back(text.to_owned());
        while self.utterances.len() > self.limit || self.utterances.iter().map(String::len).sum::<usize>() > MAX_TEXT {
            self.utterances.pop_front();
        }
        request
    }
}

#[cfg(test)]
mod conversation_tests {
    use super::*;

    #[test]
    fn processing_timeouts_are_optional_and_bounded() {
        assert_eq!(timeout_seconds(&json!({}), "response_timeout_seconds", 30, 300).unwrap(), Duration::from_secs(30));
        assert_eq!(timeout_seconds(&json!({"response_timeout_seconds": 45}), "response_timeout_seconds", 30, 300).unwrap(), Duration::from_secs(45));
        assert!(timeout_seconds(&json!({"response_timeout_seconds": 0}), "response_timeout_seconds", 30, 300).is_err());
        assert!(timeout_seconds(&json!({"response_timeout_seconds": 301}), "response_timeout_seconds", 30, 300).is_err());
        let mut worker = json!({"command": std::env::current_exe().unwrap(), "model": "model"});
        assert_eq!(Worker::new(&worker).unwrap().startup_budget(), Duration::ZERO);
        worker["persistent"] = json!(true);
        assert_eq!(Worker::new(&worker).unwrap().startup_budget(), Duration::from_secs(30));
        worker["startup_timeout_seconds"] = json!(300);
        assert_eq!(Worker::new(&worker).unwrap().startup_budget(), Duration::from_secs(300));
        worker["startup_timeout_seconds"] = json!(0);
        assert!(Worker::new(&worker).is_err());
    }

    #[test]
    fn history_is_opt_in_bounded_and_ordered() {
        let mut conversation = Conversation { limit: 0, utterances: VecDeque::new() };
        assert_eq!(conversation.request("unrecorded"), json!({"text": "unrecorded"}));
        conversation.limit = 2;
        assert_eq!(conversation.request("nine")["history"], json!([]));
        assert_eq!(conversation.request("ten")["history"], json!(["nine"]));
        assert_eq!(conversation.request("again")["history"], json!(["nine", "ten"]));
        assert_eq!(conversation.request("next")["history"], json!(["ten", "again"]));
        conversation.request(&"x".repeat(MAX_TEXT));
        assert_eq!(conversation.utterances.len(), 1);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reply {
    schema: String,
    pub(super) text: String,
}

pub(super) async fn synthesize(
    reasoning: &Reasoner<'_, '_>,
    tts: &Speech<'_, '_>,
    language: &str,
    request: Value,
    synth: &Path,
    timeout: Duration,
) -> Result<Reply> {
    tokio::time::timeout(timeout, async {
        let response = reasoning.reason(language, request).await?;
        let reply: Reply = serde_json::from_slice(&response)?;
        if reply.schema != "cpt.voice-reply/1" || reply.text.trim().is_empty() {
            return Err("invalid reasoning response".into());
        }
        tts.synthesize(language, &reply.text, synth).await?;
        Ok::<_, Box<dyn std::error::Error>>(reply)
    })
    .await
    .map_err(|_| timeout_message("reasoning or synthesis", timeout))?
}

pub(super) fn threshold(config: &Value) -> Result<u16> {
    Ok(config["vad_peak"].as_u64().filter(|n| (1..=32768).contains(n)).ok_or("cascade vad_peak must be between 1 and 32768")? as u16)
}

pub(super) fn replay(settings: &Value, input: &Path, profile: &str, output: Option<&Path>) -> Result<Value> {
    let config = &settings["cascade"][profile];
    let stt = Stt::new(&settings["providers"][required(config, "stt")?])?;
    let reasoning = Worker::new(&config["reasoning"])?;
    let tts = Worker::new(&config["tts"])?;
    let response_timeout = response_timeout_setting(config)?;
    let threshold = threshold(config)?;
    let mut reader = WavReader::open(input)?;
    if reader.spec() != MONO || !(1..=SAMPLE_RATE * 600).contains(&reader.duration()) {
        return Err("expected nonempty 16 kHz mono PCM16 WAV of at most ten minutes".into());
    }
    let activity = meeting::activity(input, threshold)?;
    if activity.len() > MAX_TURNS {
        return Err("cascade recording exceeded 64 turns".into());
    }
    let scratch = tempfile::tempdir()?;
    let mut artifact = output.map(|path| tempfile::NamedTempFile::new_in(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)).transpose()?;
    let mut sink = artifact.as_mut().map(|file| WavWriter::new(BufWriter::new(file.as_file_mut()), MONO)).transpose()?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut turns = Vec::with_capacity(activity.len());
    let (reasoner, speech) = runtime.block_on(async { tokio::try_join!(reasoning.reasoner(stt.language), tts.speech(stt.language)) })?;
    let mut conversation = reasoner.conversation();
    for (index, range) in activity.into_iter().enumerate() {
        let started = Instant::now();
        let first = range.start_ms as u32 * 16;
        let end = (range.end_ms as u32 * 16).min(reader.duration());
        let samples = end - first;
        if samples > MAX_TURN_SAMPLES {
            return Err("cascade utterance exceeded 30 seconds".into());
        }
        reader.seek(first)?;
        let wav = scratch.path().join(format!("utterance-{index}.wav"));
        let mut cut = WavWriter::create(&wav, MONO)?;
        for sample in reader.samples::<i16>().take(samples as usize) {
            cut.write_sample(sample?)?;
        }
        cut.finalize()?;
        let segments = runtime.block_on(stt.run(&wav, "microphone"))?;
        validate(&segments, "microphone", u64::from(samples).div_ceil(16))?;
        if segments.is_empty() {
            continue;
        }
        let text = segments.iter().map(|segment| segment.text.as_str()).collect::<Vec<_>>().join(" ");
        let synth = scratch.path().join(format!("reply-{index}.wav"));
        let reply = runtime.block_on(synthesize(&reasoner, &speech, stt.language, conversation.request(&text), &synth, response_timeout))?;
        let mut audio = WavReader::open(&synth)?;
        let duration = audio.duration();
        if audio.spec() != MONO || !(1..=MAX_TURN_SAMPLES).contains(&duration) {
            return Err("expected nonempty TTS PCM16 mono at 16 kHz, at most 30 seconds".into());
        }
        for sample in audio.samples::<i16>() {
            let sample = sample?;
            if let Some(wav) = &mut sink {
                wav.write_sample(sample)?;
            }
        }
        turns.push(json!({
            "start_ms": range.start_ms, "end_ms": range.end_ms, "text": text,
            "reply": reply.text, "reply_samples": duration, "processing_ms": started.elapsed().as_millis(),
        }));
    }
    runtime.block_on(reasoner.finish())?;
    runtime.block_on(speech.finish())?;
    if let Some(sink) = sink.take() {
        sink.finalize()?;
    }
    drop(sink);
    if let (Some(artifact), Some(path)) = (artifact, output) {
        artifact.persist_noclobber(path)?;
    }
    Ok(json!({
        "schema": "cpt.voice-cascade-report/1", "profile": profile, "language": stt.language,
        "models": {"stt": stt.model, "reasoning": reasoning.model, "tts": tts.model}, "turns": turns,
    }))
}
