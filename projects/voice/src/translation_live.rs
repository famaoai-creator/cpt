use super::cascade::{Worker, MAX_TURN_SAMPLES, MONO};
use super::cascade_live::{packet, read_input, VoiceActivity};
use super::text_worker::PersistentTextWorker;
use super::{
    required,
    stream::{join_streams, TranslationStages, TranslationWindow},
    validate, Result, Stt, SAMPLE_RATE,
};
use cpt_client::Cpt;
use hound::{WavReader, WavWriter};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    ffi::OsStr,
    time::{Duration, Instant},
};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::{sleep_until, Instant as TokioInstant};

const FRAME: usize = 320;

#[derive(Clone, Copy)]
struct WindowBoundary {
    nominal: usize,
    maximum: usize,
    quiet_frames: usize,
    early_quiet_frames: Option<usize>,
}

impl WindowBoundary {
    async fn read(
        self,
        pcm: &mut mpsc::Receiver<Vec<i16>>,
        vad: VoiceActivity,
    ) -> (Vec<i16>, Option<usize>) {
        let mut samples = Vec::with_capacity(self.maximum * FRAME);
        let mut speech_end = None;
        let mut quiet = 0;
        for count in 1..=self.maximum {
            let Some(frame) = pcm.recv().await else { break };
            if vad.detects(&frame) {
                speech_end = Some(samples.len() + frame.len());
                quiet = 0;
            } else {
                quiet += 1;
            }
            samples.extend(frame);
            if speech_end.is_some()
                && self
                    .early_quiet_frames
                    .is_some_and(|frames| quiet >= frames)
            {
                break;
            }
            if count >= self.nominal && (speech_end.is_none() || quiet >= self.quiet_frames) {
                break;
            }
        }
        (samples, speech_end)
    }
}

struct Translation {
    text: String,
    audio: Vec<i16>,
    input_start_sample: u64,
    input_end_sample: u64,
    processing_ms: u64,
    stages: TranslationStages,
    ready_at: Instant,
    source_text: Option<String>,
}

struct Models<'a> {
    stt: Stt<'a>,
    translator: Option<Translator<'a>>,
    tts: Worker<'a>,
    target: &'a str,
    include_source_text: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextTranslation {
    schema: String,
    text: String,
}

enum Translator<'a> {
    PerWindow(Worker<'a>),
    Persistent(Box<PersistentTextWorker>),
}

pub(super) fn worker(settings: &Value, profile: &str, target: &str) -> Result<()> {
    let config = &settings["translation"][profile];
    let stt = Stt::new(&settings["providers"][required(config, "stt")?])?;
    let translator_config = config.get("translator");
    let include_source_text = config
        .get("include_source_text")
        .map_or(Some(false), Value::as_bool)
        .ok_or("translation include_source_text must be boolean")?;
    if include_source_text && translator_config.is_none() {
        return Err(
            "translation include_source_text requires separate transcription and translation"
                .into(),
        );
    }
    if translator_config.is_none() && (stt.weights.is_none() || target != "en") {
        return Err(
            "direct local translation requires a whisper-cpp profile and English output".into(),
        );
    }
    let tts = Worker::new(&config["tts"])?;
    let vad = VoiceActivity::from_settings(config)?;
    let frames = config["window_ms"]
        .as_u64()
        .filter(|ms| (1000..=8000).contains(ms) && ms.is_multiple_of(20))
        .ok_or("translation window_ms must be a multiple of 20 between 1000 and 8000")?
        as usize
        / 20;
    let extension = config
        .get("window_extension_ms")
        .map_or(Some(0), Value::as_u64)
        .filter(|ms| *ms <= 4000 && ms.is_multiple_of(20))
        .ok_or("translation window_extension_ms must be a multiple of 20 between 0 and 4000")?;
    let early_quiet_frames = config.get("early_commit_silence_ms").map(|value| {
        value.as_u64().filter(|ms| (300..=2000).contains(ms) && ms.is_multiple_of(20))
            .map(|ms| (ms / 20) as usize)
            .ok_or("translation early_commit_silence_ms must be a multiple of 20 between 300 and 2000")
    }).transpose()?;
    let window = WindowBoundary {
        nominal: frames,
        maximum: frames + (extension / 20) as usize,
        quiet_frames: 12,
        early_quiet_frames,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let translator = match translator_config {
            Some(config) if config["persistent"].as_bool() == Some(true) => {
                Some(Translator::Persistent(Box::new(
                    tokio::time::timeout(
                        Duration::from_secs(10),
                        PersistentTextWorker::start(
                            Cpt::path_setting(config, "command")?,
                            &[
                                "cpt.voice-text-translate-stream/1",
                                required(config, "model")?,
                                stt.language,
                                target,
                            ],
                            &super::worker_env(config)?,
                        ),
                    )
                    .await
                    .map_err(|_| "persistent translator startup timed out")??,
                )))
            }
            Some(config) => Some(Translator::PerWindow(Worker::new(config)?)),
            None => None,
        };
        let models = Models {
            stt,
            translator,
            tts,
            target,
            include_source_text,
        };
        let (pcm_tx, pcm_rx) = mpsc::channel(window.maximum * 2);
        let (result_tx, result_rx) = mpsc::channel(2);
        let mut output = tokio::io::stdout();
        packet(&mut output, 2, br#"{"type":"ready"}"#).await?;
        let ((), ((), ())) = join_streams(
            read_input(tokio::io::stdin(), pcm_tx),
            join_streams(
                translate(pcm_rx, result_tx, models, window, vad),
                emit(output, result_rx),
            ),
        )
        .await?;
        Ok::<(), Box<dyn std::error::Error>>(())
    });
    runtime.shutdown_background();
    result
}

async fn translate(
    mut pcm: mpsc::Receiver<Vec<i16>>,
    output: mpsc::Sender<Translation>,
    mut models: Models<'_>,
    window: WindowBoundary,
    vad: VoiceActivity,
) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let mut input_cursor = 0;
    loop {
        let (samples, speech_end) = window.read(&mut pcm, vad).await;
        if samples.is_empty() {
            if let Some(Translator::Persistent(worker)) = models.translator {
                worker.finish().await?;
            }
            return Ok(());
        }
        let start = input_cursor;
        let length = samples.len() as u64;
        input_cursor += length;
        let Some(speech_end) = speech_end else {
            continue;
        };
        let processing_started = Instant::now();
        let directory = tempfile::tempdir_in(scratch.path())?;
        let input = directory.path().join("source.wav");
        let spoken = directory.path().join("target.wav");
        let mut wav = WavWriter::create(&input, MONO)?;
        for sample in samples {
            wav.write_sample(sample)?;
        }
        wav.finalize()?;
        let result = tokio::time::timeout(Duration::from_secs(12), async {
            let stage = Instant::now();
            let segments = if models.translator.is_some() {
                models.stt.run(&input, "microphone").await?
            } else {
                models.stt.translate_to_english(&input).await?
            };
            let recognition_ms = stage.elapsed().as_millis() as u64;
            validate(&segments, "translation", length.div_ceil(16))?;
            if segments.is_empty() {
                return Ok(None);
            }
            let text = segments
                .into_iter()
                .map(|segment| segment.text)
                .collect::<Vec<_>>()
                .join(" ");
            let source_text =
                (models.include_source_text && text.len() <= 2048).then(|| text.clone());
            let stage = Instant::now();
            let text = if let Some(translator) = &mut models.translator {
                let response = match translator {
                    Translator::PerWindow(worker) => {
                        worker
                            .call(
                                "cpt.voice-text-translate/1",
                                models.stt.language,
                                &text,
                                &[OsStr::new(models.target)],
                                true,
                            )
                            .await?
                    }
                    Translator::Persistent(worker) => {
                        worker.exchange(&json!({"text": text}), 32 * 1024).await?
                    }
                };
                let translated: TextTranslation = serde_json::from_slice(&response)?;
                if translated.schema != "cpt.voice-text-translation/1"
                    || translated.text.trim().is_empty()
                {
                    return Err("invalid text translation response".into());
                }
                translated.text
            } else {
                text
            };
            let text_translation_ms = models
                .translator
                .is_some()
                .then(|| stage.elapsed().as_millis() as u64);
            let stage = Instant::now();
            models
                .tts
                .call(
                    "cpt.voice-tts/1",
                    models.target,
                    &text,
                    &[spoken.as_os_str()],
                    false,
                )
                .await?;
            let synthesis_ms = stage.elapsed().as_millis() as u64;
            let wav = WavReader::open(spoken)?;
            if wav.spec() != MONO || !(1..=MAX_TURN_SAMPLES).contains(&wav.duration()) {
                return Err("invalid translation synthesis output".into());
            }
            let audio = wav
                .into_samples::<i16>()
                .collect::<std::result::Result<_, _>>()?;
            Ok::<_, Box<dyn std::error::Error>>(Some(Translation {
                text,
                audio,
                input_start_sample: start,
                input_end_sample: input_cursor,
                processing_ms: processing_started.elapsed().as_millis() as u64,
                stages: TranslationStages {
                    speech_end_sample: start + speech_end as u64,
                    recognition_ms,
                    text_translation_ms,
                    synthesis_ms,
                },
                ready_at: Instant::now(),
                source_text,
            }))
        })
        .await
        .map_err(|_| "local translation window timed out")??;
        if let Some(result) = result {
            output
                .send(result)
                .await
                .map_err(|_| "translation output closed")?;
        }
    }
}

async fn emit(
    mut output: impl AsyncWriteExt + Unpin,
    mut translations: mpsc::Receiver<Translation>,
) -> Result<()> {
    let mut sequence = 0_u64;
    let mut caption = 0_u64;
    let mut output_cursor = 0;
    while let Some(translation) = translations.recv().await {
        let window = TranslationWindow {
            input_start_sample: translation.input_start_sample,
            input_end_sample: translation.input_end_sample,
            output_start_sample: output_cursor,
            output_end_sample: output_cursor + translation.audio.len() as u64,
            processing_ms: translation.processing_ms,
            output_queue_ms: translation.ready_at.elapsed().as_millis() as u64,
            stages: Some(translation.stages),
        };
        output_cursor = window.output_end_sample;
        let mut message = json!({
            "type":"caption","seq":caption,"text":translation.text,"source_window":window
        });
        if let Some(source_text) = translation.source_text {
            message["source_text"] = json!(source_text);
        }
        packet(&mut output, 2, &serde_json::to_vec(&message)?).await?;
        caption += 1;
        let mut due = TokioInstant::now();
        for chunk in translation.audio.chunks(FRAME) {
            sleep_until(due).await;
            let mut body = [0; 16 + FRAME * 2];
            body[..8].copy_from_slice(&sequence.to_le_bytes());
            body[8..16].copy_from_slice(&(sequence * 20).to_le_bytes());
            for (bytes, sample) in body[16..].as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
                *bytes = sample.to_le_bytes();
            }
            packet(&mut output, 1, &body[..16 + chunk.len() * 2]).await?;
            sequence += 1;
            let frame_duration =
                Duration::from_micros(chunk.len() as u64 * 1_000_000 / u64::from(SAMPLE_RATE));
            due += frame_duration;
            let now = TokioInstant::now();
            if due + Duration::from_millis(20) <= now {
                due = now + frame_duration;
            }
        }
        sleep_until(due).await;
    }
    packet(&mut output, 2, br#"{"type":"end"}"#).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn window_extension_keeps_speech_and_the_following_pause_together() {
        let window = WindowBoundary {
            nominal: 5,
            maximum: 10,
            quiet_frames: 2,
            early_quiet_frames: None,
        };
        let (tx, mut rx) = mpsc::channel(16);
        for marker in [0, 0, 1000, 1000, 1000, 1000, -1000, 0, 0, 3000, 0, 0] {
            tx.send(vec![marker; FRAME]).await.unwrap();
        }
        drop(tx);
        let (first, active) = window.read(&mut rx, VoiceActivity::Peak(100)).await;
        assert!(active.is_some());
        assert_eq!(first.len(), 9 * FRAME);
        assert_eq!(active, Some(7 * FRAME));
        assert_eq!(first[6 * FRAME], -1000);
        let (second, active) = window.read(&mut rx, VoiceActivity::Peak(100)).await;
        assert!(active.is_some());
        assert_eq!(second.len(), 3 * FRAME);
        assert_eq!(second[0], 3000);
    }

    #[tokio::test]
    async fn early_commit_waits_for_a_real_pause_and_preserves_the_next_phrase() {
        let window = WindowBoundary {
            nominal: 15,
            maximum: 17,
            quiet_frames: 2,
            early_quiet_frames: Some(3),
        };
        let (tx, mut rx) = mpsc::channel(16);
        for marker in [0, 0, 0, 0, 1000, 0, 0, -1000, 0, 0, 0, 3000] {
            tx.send(vec![marker; FRAME]).await.unwrap();
        }
        drop(tx);
        let (first, active) = window.read(&mut rx, VoiceActivity::Peak(100)).await;
        assert!(active.is_some());
        assert_eq!(first.len(), 11 * FRAME);
        assert_eq!(first[7 * FRAME], -1000);
        let (second, active) = window.read(&mut rx, VoiceActivity::Peak(100)).await;
        assert!(active.is_some());
        assert_eq!(second, vec![3000; FRAME]);
    }

    #[tokio::test]
    async fn continuous_speech_hits_the_limit_and_silence_does_not_extend() {
        let window = WindowBoundary {
            nominal: 5,
            maximum: 7,
            quiet_frames: 2,
            early_quiet_frames: None,
        };
        let (tx, mut rx) = mpsc::channel(16);
        for marker in [
            0, 0, 0, 0, 0, 1000, 1000, 1000, 1000, 1000, 1000, 1000, 1000,
        ] {
            tx.send(vec![marker; FRAME]).await.unwrap();
        }
        let (silence, active) = window.read(&mut rx, VoiceActivity::Peak(100)).await;
        assert_eq!(active, None);
        assert_eq!(silence.len(), 5 * FRAME);
        let (speech, active) = window.read(&mut rx, VoiceActivity::Peak(100)).await;
        assert!(active.is_some());
        assert_eq!(speech.len(), 7 * FRAME);
        assert_eq!(rx.recv().await.unwrap(), vec![1000; FRAME]);
    }
}
