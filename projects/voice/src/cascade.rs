use super::audio::{read_synthesis, VoiceActivity, MAX_TURN_SAMPLES, MONO};
use super::workers::{timeout_message, timeout_seconds, Reasoner, Speech, Worker, MAX_TEXT};
use super::{meeting, required, validate, Result, Stt, SAMPLE_RATE};
use hound::{WavReader, WavWriter};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::BufWriter;
use std::path::Path;
use std::time::{Duration, Instant};

const MAX_TURNS: usize = 64;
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

pub(super) struct Conversation {
    limit: usize,
    utterances: VecDeque<String>,
}

impl Reasoner<'_, '_> {
    pub(super) fn conversation(&self) -> Conversation {
        Conversation { limit: self.history_turns(), utterances: VecDeque::new() }
    }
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
        let done = crate::stage("generating reply");
        let response = reasoning.reason(language, request).await?;
        done();
        let reply: Reply = serde_json::from_slice(&response)?;
        if reply.schema != "cpt.voice-reply/1" || reply.text.trim().is_empty() {
            return Err("invalid reasoning response".into());
        }
        let done = crate::stage("synthesizing speech");
        tts.synthesize(language, &reply.text, synth).await?;
        done();
        Ok::<_, Box<dyn std::error::Error>>(reply)
    })
    .await
    .map_err(|_| timeout_message("reasoning or synthesis", timeout))?
}

pub(super) fn replay(settings: &Value, input: &Path, profile: &str, output: Option<&Path>) -> Result<Value> {
    let config = &settings["cascade"][profile];
    let stt = Stt::new(&settings["providers"][required(config, "stt")?])?;
    let reasoning = Worker::new(&config["reasoning"])?;
    let tts = Worker::new(&config["tts"])?;
    let response_timeout = response_timeout_setting(config)?;
    let threshold = VoiceActivity::from_settings(config)?;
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
        let audio = read_synthesis(&synth)?;
        let duration = audio.len();
        for sample in audio {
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
