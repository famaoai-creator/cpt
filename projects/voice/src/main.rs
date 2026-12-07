use cpt_client::Cpt;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

mod cascade;
mod cascade_live;
mod meeting;
mod meeting_screen;
mod meeting_summary;
mod stream;
mod text_worker;
mod translation_live;
mod turn;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SAMPLE_RATE: u32 = 16_000;
const MAX_SECONDS: u32 = 2 * 60 * 60;
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const TRACKS: [&str; 2] = ["microphone", "playback"];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcript {
    schema: String,
    segments: Vec<Segment>,
}

fn split(input: &Path, outputs: [&Path; 2]) -> Result<(u64, String)> {
    let mut reader = WavReader::open(input)?;
    let mono = WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    if reader.spec()
        != (WavSpec {
            channels: 2,
            ..mono
        })
        || reader.len() % 2 != 0
        || reader.duration() == 0
        || reader.duration() > SAMPLE_RATE * MAX_SECONDS
    {
        return Err(
            "expected a nonempty 16 kHz stereo PCM16 recording of at most two hours".into(),
        );
    }
    let duration_ms = (u64::from(reader.duration()) * 1000).div_ceil(u64::from(SAMPLE_RATE));
    let mut mic = WavWriter::create(outputs[0], mono)?;
    let mut playback = WavWriter::create(outputs[1], mono)?;
    let mut hash = Sha256::new();
    let mut samples = reader.samples::<i16>();
    while let Some(sample) = samples.next() {
        let left = sample?;
        let right = samples.next().ok_or("incomplete stereo frame")??;
        mic.write_sample(left)?;
        playback.write_sample(right)?;
        let [a, b] = left.to_le_bytes();
        let [c, d] = right.to_le_bytes();
        hash.update([a, b, c, d]);
    }
    mic.finalize()?;
    playback.finalize()?;
    Ok((duration_ms, format!("{:x}", hash.finalize())))
}

async fn transcribe_worker(
    command: &str,
    model: &str,
    language: &str,
    input: &Path,
    track: &str,
    timeout: Duration,
) -> Result<Vec<Segment>> {
    let mut child = Command::new(command)
        .args(["cpt.voice-transcribe/1", model, language, track])
        .arg(input)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut output = Vec::new();
    let mut stdout = child.stdout.take().ok_or("missing worker stdout")?;
    tokio::time::timeout(timeout, async {
        (&mut stdout)
            .take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut output)
            .await?;
        if output.len() > MAX_RESPONSE {
            return Err("voice worker response exceeded 4 MiB".into());
        }
        if !child.wait().await?.success() {
            return Err(format!("voice worker failed on {track}").into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| format!("voice worker timed out on {track}"))??;
    let transcript: Transcript = serde_json::from_slice(&output)
        .map_err(|_| format!("invalid voice worker JSON on {track}"))?;
    if transcript.schema != "cpt.voice-transcript/1" {
        return Err(format!("invalid transcript schema on {track}").into());
    }
    Ok(transcript.segments)
}

#[derive(Deserialize)]
struct WhisperTranscript {
    transcription: Vec<WhisperSegment>,
}

#[derive(Deserialize)]
struct WhisperSegment {
    offsets: WhisperOffsets,
    text: String,
}

#[derive(Deserialize)]
struct WhisperOffsets {
    from: u64,
    to: u64,
}

fn normalize_whisper(transcript: WhisperTranscript) -> Result<Vec<Segment>> {
    let mut segments: Vec<Segment> = Vec::new();
    for item in transcript.transcription {
        let text = item.text.trim();
        if text.is_empty() {
            continue;
        }
        let start_ms = item.offsets.from;
        let end_ms = item.offsets.to;
        if start_ms == end_ms {
            // Whisper can emit a trailing token at the previous segment's endpoint.
            // Preserve its text without inventing a positive duration.
            let previous = segments
                .last_mut()
                .filter(|previous| previous.end_ms == start_ms)
                .ok_or("whisper.cpp returned an unanchored zero-duration segment")?;
            if item.text.starts_with(char::is_whitespace) {
                previous.text.push(' ');
            }
            previous.text.push_str(text);
            continue;
        }
        segments.push(Segment {
            start_ms,
            end_ms,
            text: text.to_owned(),
        });
    }
    Ok(segments)
}

fn validate(segments: &[Segment], track: &str, duration_ms: u64) -> Result<()> {
    if segments
        .iter()
        .any(|s| s.start_ms >= s.end_ms || s.end_ms > duration_ms || s.text.trim().is_empty())
        || segments
            .windows(2)
            .any(|pair| pair[0].end_ms > pair[1].start_ms)
    {
        return Err(format!("invalid transcript timestamps or text on {track}").into());
    }
    Ok(())
}

fn required<'a>(settings: &'a Value, key: &str) -> Result<&'a str> {
    settings[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("missing voice setting {key}").into())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [worker, exe, profile] if worker == "cascade-worker" => {
            return cascade_live::worker(&Cpt::new(exe).extension_settings("voice")?, profile);
        }
        [worker, exe, profile, target] if worker == "translation-worker" => {
            return translation_live::worker(
                &Cpt::new(exe).extension_settings("voice")?,
                profile,
                target,
            );
        }
        _ => {}
    }
    let [flag, exe, verb, input, provider, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-voice --settings <absolute-cpt> <transcribe-meeting|transcribe-timeline|transcribe-event|replay-half-duplex|replay-cascade|replay-duplex|replay-translation|live-cascade|live-duplex|live-translation> <relative-input-or-event> <provider> [--event <id>] [--output <relative-wav>] [--play for live commands]\n       cpt-voice --settings <absolute-cpt> meeting-memo <event-id> <provider> <history-query>".into());
    };
    if flag != "--settings" {
        return Err("expected --settings".into());
    }
    let settings = Cpt::new(exe).extension_settings("voice")?;
    let folder = Path::new(Cpt::path_setting(&settings, "folder")?).canonicalize()?;
    let output = match (verb.as_str(), rest) {
        ("meeting-memo", [query]) => {
            meeting::memo(exe, &settings, &folder, input, provider, query, None)?
        }
        ("meeting-memo", [query, flag, start, end]) if flag == "--window" => meeting::memo(
            exe,
            &settings,
            &folder,
            input,
            provider,
            query,
            Some((start.parse()?, end.parse()?)),
        )?,
        ("transcribe-meeting", []) => transcribe(
            &settings,
            &meeting::recording(&folder, input)?,
            provider,
            None,
        )?,
        ("transcribe-timeline", []) => meeting::timeline(
            &settings,
            &folder,
            &meeting::recording(&folder, input)?,
            provider,
        )?,
        ("transcribe-event", []) => {
            meeting::event(&Cpt::new(exe), &settings, &folder, input, provider)?
        }
        (verb, args)
            if matches!(
                verb,
                "replay-half-duplex"
                    | "replay-cascade"
                    | "replay-duplex"
                    | "replay-translation"
                    | "live-cascade"
                    | "live-duplex"
                    | "live-translation"
            ) =>
        {
            let (event, args) = match args {
                [flag, event, rest @ ..]
                    if flag == "--event"
                        && matches!(verb, "replay-duplex" | "replay-translation") =>
                {
                    (Some(event.as_str()), rest)
                }
                _ => (None, args),
            };
            let (play, args) = if verb.starts_with("live-") {
                match args {
                    [flag, rest @ ..] if flag == "--play" => (true, rest),
                    [rest @ .., flag] if flag == "--play" => (true, rest),
                    _ => (false, args),
                }
            } else {
                (false, args)
            };
            let output = match args {
                [] => None,
                [flag, name] if flag == "--output" => {
                    let path = Path::new(name);
                    if path.components().count() != 1
                        || path.file_name().is_none()
                        || path.extension().and_then(|ext| ext.to_str()) != Some("wav")
                    {
                        return Err("output must be a WAV filename in the configured folder".into());
                    }
                    Some(folder.join(path))
                }
                _ => return Err("expected --output <wav-filename>".into()),
            };
            if let Some(mode) = verb.strip_prefix("live-") {
                stream::run(
                    mode,
                    &settings,
                    stream::Source::Device {
                        cpt: exe,
                        event: input,
                        play,
                    },
                    provider,
                    output.as_deref(),
                )?
            } else {
                let input = meeting::recording(&folder, input)?;
                if verb == "replay-half-duplex" {
                    cascade::replay(&settings, &input, provider, output.as_deref())?
                } else {
                    stream::run(
                        &verb["replay-".len()..],
                        &settings,
                        stream::Source::Recording {
                            path: &input,
                            cpt: exe,
                            event,
                        },
                        provider,
                        output.as_deref(),
                    )?
                }
            }
        }
        _ => return Err("unknown voice command or unexpected arguments".into()),
    };
    println!("{output}");
    Ok(())
}

struct Stt<'a> {
    command: &'a str,
    weights: Option<&'a str>,
    initial_prompt: Option<&'a str>,
    model: &'a str,
    language: &'a str,
    timeout: Duration,
}

impl<'a> Stt<'a> {
    fn new(config: &'a Value) -> Result<Self> {
        let command = Cpt::path_setting(config, "command")?;
        let adapter = config.get("adapter").map(|v| v.as_str().unwrap_or(""));
        let weights = match adapter {
            Some("whisper-cpp") => Some(Cpt::path_setting(config, "weights")?),
            Some("command") | None => None,
            _ => return Err("unsupported voice adapter".into()),
        };
        let initial_prompt = match config.get("initial_prompt") {
            None => None,
            Some(_) if weights.is_none() => {
                return Err("initial_prompt requires whisper-cpp".into())
            }
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|prompt| {
                        !prompt.trim().is_empty() && prompt.len() <= 4096 && !prompt.contains('\0')
                    })
                    .ok_or("initial_prompt must be nonempty text of at most 4096 bytes")?,
            ),
        };
        let model = required(config, "model")?;
        let language = required(config, "language")?;
        let seconds = match config.get("timeout_seconds") {
            None => 600,
            Some(value) => value
                .as_u64()
                .filter(|n| (1..=3600).contains(n))
                .ok_or("timeout_seconds must be between 1 and 3600")?,
        };
        Ok(Self {
            command,
            weights,
            initial_prompt,
            model,
            language,
            timeout: Duration::from_secs(seconds),
        })
    }

    async fn translate_to_english(&self, wav: &Path) -> Result<Vec<Segment>> {
        let weights = self
            .weights
            .ok_or("local translation needs a whisper-cpp profile")?;
        self.transcribe_whisper(weights, wav, "translation", true)
            .await
    }

    async fn transcribe_whisper(
        &self,
        weights: &str,
        wav: &Path,
        track: &str,
        translate: bool,
    ) -> Result<Vec<Segment>> {
        let prefix = wav.with_extension("");
        let mut command = Command::new(self.command);
        if translate {
            command.arg("-tr");
        } else if let Some(prompt) = self.initial_prompt {
            command.args(["--prompt", prompt]);
        }
        let mut child = command
            .args(["-m", weights, "-l", self.language, "-oj", "-of"])
            .arg(&prefix)
            .arg("-f")
            .arg(wav)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        if !tokio::time::timeout(self.timeout, child.wait())
            .await
            .map_err(|_| format!("whisper.cpp timed out on {track}"))??
            .success()
        {
            return Err(format!("whisper.cpp failed on {track}").into());
        }

        let mut output = Vec::new();
        std::fs::File::open(prefix.with_extension("json"))?
            .take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut output)?;
        if output.len() > MAX_RESPONSE {
            return Err("whisper.cpp response exceeded 4 MiB".into());
        }
        let transcript: WhisperTranscript = serde_json::from_slice(&output)
            .map_err(|_| format!("invalid whisper.cpp JSON on {track}"))?;
        normalize_whisper(transcript)
    }

    async fn run(&self, wav: &Path, track: &str) -> Result<Vec<Segment>> {
        match self.weights {
            Some(weights) => self.transcribe_whisper(weights, wav, track, false).await,
            None => {
                transcribe_worker(
                    self.command,
                    self.model,
                    self.language,
                    wav,
                    track,
                    self.timeout,
                )
                .await
            }
        }
    }
}

fn transcribe(settings: &Value, input: &Path, provider: &str, vad: Option<u16>) -> Result<Value> {
    let stt = Stt::new(&settings["providers"][provider])?;
    let padding = settings
        .get("meeting_trim_padding_ms")
        .map(|value| {
            value
                .as_u64()
                .filter(|ms| *ms <= 2000)
                .ok_or("meeting_trim_padding_ms must be an integer from 0 to 2000")
        })
        .transpose()?;
    let builder = tempfile::Builder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = builder;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
        builder
    };
    let scratch = builder.tempdir()?;
    let mic = scratch.path().join("microphone.wav");
    let playback = scratch.path().join("playback.wav");
    let (duration_ms, pcm_sha256) = split(input, [&mic, &playback])?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut tracks = Vec::with_capacity(TRACKS.len());
    for (track, wav) in TRACKS.into_iter().zip([mic, playback]) {
        let activity = vad
            .map(|threshold| meeting::activity(&wav, threshold))
            .transpose()?;
        let segments = if activity.as_ref().is_some_and(Vec::is_empty) {
            vec![]
        } else if let (Some(padding), Some(ranges)) = (padding, activity.as_deref()) {
            let start = ranges[0].start_ms.saturating_sub(padding);
            let end = (ranges[ranges.len() - 1].end_ms + padding).min(duration_ms);
            let cropped = scratch.path().join(format!("{track}-trimmed.wav"));
            let mut reader = WavReader::open(&wav)?;
            let samples_per_ms = SAMPLE_RATE / 1000;
            let first = start as u32 * samples_per_ms;
            let last = (end as u32 * samples_per_ms).min(reader.duration());
            reader.seek(first)?;
            let mut writer = WavWriter::create(&cropped, reader.spec())?;
            for sample in reader.samples::<i16>().take((last - first) as usize) {
                writer.write_sample(sample?)?;
            }
            writer.finalize()?;
            let mut segments = runtime.block_on(stt.run(&cropped, track))?;
            validate(&segments, track, end - start)?;
            for segment in &mut segments {
                segment.start_ms += start;
                segment.end_ms += start;
            }
            segments
        } else {
            runtime.block_on(stt.run(&wav, track))?
        };
        validate(&segments, track, duration_ms)?;
        let mut result = json!({"track": track, "segments": segments});
        if let Some(activity) = activity {
            result["activity"] = serde_json::to_value(activity)?;
        }
        tracks.push(result);
    }
    Ok(json!({
        "schema": "cpt.meeting-transcript/1",
        "source_pcm_sha256": pcm_sha256,
        "duration_ms": duration_ms,
        "provider": provider,
        "model": stt.model,
        "language": stt.language,
        "tracks": tracks,
    }))
}

#[cfg(test)]
mod whisper_tests {
    use super::*;

    #[test]
    fn preserves_trailing_tokens_at_the_preceding_segment_boundary() {
        let raw = r#"{"transcription":[
            {"offsets":{"from":0,"to":2000},"text":"番号は"},
            {"offsets":{"from":2000,"to":4000},"text":"427"},
            {"offsets":{"from":4000,"to":4000},"text":"です"}
        ]}"#;
        let segments = normalize_whisper(serde_json::from_str(raw).unwrap()).unwrap();
        validate(&segments, "playback", 8000).unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[1].text, "427です");
        assert_eq!(segments[1].end_ms, 4000);
    }
}
