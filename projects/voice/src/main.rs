use cpt_client::Cpt;
use cpt_client::Sha256;
use hound::{WavReader, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

mod audio;
mod cascade;
mod cascade_live;
mod events;
mod interruption;
mod meeting;
mod meeting_screen;
mod meeting_summary;
mod meeting_transcript;
mod persistent_worker;
mod provide;
mod stream;
mod translation_live;
mod turn;
mod workers;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

use cpt_client::pcm::SAMPLE_RATE;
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
    let mono = audio::MONO;
    if reader.spec() != (WavSpec { channels: 2, ..mono }) || reader.len() % 2 != 0 || reader.duration() == 0 || reader.duration() > SAMPLE_RATE * MAX_SECONDS {
        return Err("expected a nonempty 16 kHz stereo PCM16 recording of at most two hours".into());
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
    Ok((duration_ms, hash.finish_hex()))
}

/// Copy a split recording's two mono tracks (microphone, playback) to `outputs`: both 16 kHz
/// PCM16 mono of the same length. Its duration, and the SHA-256 of the PCM as one stereo
/// recording of them would have it (left microphone, right playback).
fn copy_tracks(inputs: [&Path; 2], outputs: [&Path; 2]) -> Result<(u64, String)> {
    let mono = audio::MONO;
    let [mut mic_in, mut playback_in] = [WavReader::open(inputs[0])?, WavReader::open(inputs[1])?];
    if [&mic_in, &playback_in].iter().any(|reader| reader.spec() != mono || reader.duration() == 0 || reader.duration() > SAMPLE_RATE * MAX_SECONDS)
        || mic_in.duration() != playback_in.duration()
    {
        return Err("expected two nonempty 16 kHz mono PCM16 tracks of the same length, of at most two hours".into());
    }
    let duration_ms = (u64::from(mic_in.duration()) * 1000).div_ceil(u64::from(SAMPLE_RATE));
    let mut mic = WavWriter::create(outputs[0], mono)?;
    let mut playback = WavWriter::create(outputs[1], mono)?;
    let mut hash = Sha256::new();
    for (left, right) in mic_in.samples::<i16>().zip(playback_in.samples::<i16>()) {
        let (left, right) = (left?, right?);
        mic.write_sample(left)?;
        playback.write_sample(right)?;
        let [a, b] = left.to_le_bytes();
        let [c, d] = right.to_le_bytes();
        hash.update([a, b, c, d]);
    }
    mic.finalize()?;
    playback.finalize()?;
    Ok((duration_ms, hash.finish_hex()))
}

async fn transcribe_worker(command: &str, model: &str, language: &str, input: &Path, track: &str, timeout: Duration, env: &[String]) -> Result<Vec<Segment>> {
    let mut child = worker(command, env)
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
        (&mut stdout).take(MAX_RESPONSE as u64 + 1).read_to_end(&mut output).await?;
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
    let transcript: Transcript = serde_json::from_slice(&output).map_err(|_| format!("invalid voice worker JSON on {track}"))?;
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
            let previous =
                segments.last_mut().filter(|previous| previous.end_ms == start_ms).ok_or("whisper.cpp returned an unanchored zero-duration segment")?;
            if item.text.starts_with(char::is_whitespace) {
                previous.text.push(' ');
            }
            previous.text.push_str(text);
            continue;
        }
        segments.push(Segment { start_ms, end_ms, text: text.to_owned() });
    }
    Ok(segments)
}

fn validate(segments: &[Segment], track: &str, duration_ms: u64) -> Result<()> {
    if segments.iter().any(|s| s.start_ms >= s.end_ms || s.end_ms > duration_ms || s.text.trim().is_empty())
        || segments.windows(2).any(|pair| pair[0].end_ms > pair[1].start_ms)
    {
        return Err(format!("invalid transcript timestamps or text on {track}").into());
    }
    Ok(())
}

fn required<'a>(settings: &'a Value, key: &str) -> Result<&'a str> {
    settings[key].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| format!("missing voice setting {key}").into())
}

/// What of this process's environment a worker of voice.toml (a recognizer, a translator,
/// an OCR program) starts with: where programs and libraries are, who and where the user
/// is, the locale and a temporary folder. Nothing else: not cpt's variables (its state, a
/// console grant) and not the person's other secrets.
pub(crate) const WORKER_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TMPDIR",
    "TZ",
    #[cfg(windows)]
    "SystemRoot",
    #[cfg(windows)]
    "USERPROFILE",
    #[cfg(windows)]
    "TEMP",
    #[cfg(windows)]
    "TMP",
];

/// The variables a worker's setting adds to [`WORKER_ENV`] (`env = ["OPENAI_API_KEY"]`): at
/// most 16 names of capitals, digits and `_`.
pub(crate) fn worker_env(config: &Value) -> Result<Vec<String>> {
    let Some(names) = config.get("env") else { return Ok(Vec::new()) };
    names
        .as_array()
        .filter(|a| a.len() <= 16)
        .and_then(|a| {
            a.iter()
                .map(|x| {
                    x.as_str()
                        .filter(|n| !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
                        .map(str::to_owned)
                })
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| "env lists at most 16 names of variables (A-Z, 0-9, _) the worker is given".into())
}

/// A worker of voice.toml as `Command::new` would make it, with only [`WORKER_ENV`] and the
/// names its setting lists (`extra`, from [`worker_env`]).
pub(crate) fn worker(program: impl AsRef<std::ffi::OsStr>, extra: &[String]) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for name in WORKER_ENV.iter().copied().chain(extra.iter().map(String::as_str)) {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

// Each CLI process owns a single session. Keep progress off both PCM and JSON pipes.
static STATUS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
fn status(message: &str) {
    if STATUS.get() == Some(&true) {
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), "[voice] {message}");
    }
}
fn stage(name: &'static str) -> impl FnOnce() {
    status(name);
    let start = std::time::Instant::now();
    move || status(&format!("{name} completed in {} ms", start.elapsed().as_millis()))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [worker, exe, profile] if worker == "cascade-worker" => {
            let _ = STATUS.set(std::env::var_os("VOICE_LIVE_STATUS").is_some());
            return cascade_live::worker(&Cpt::new(exe).extension_settings("voice")?, profile);
        }
        [worker, exe, profile, target] if worker == "translation-worker" => {
            return translation_live::worker(&Cpt::new(exe).extension_settings("voice")?, profile, target);
        }
        [verb] if verb == "check-settings" => {
            // Whether voice.toml's new values hold, before they are saved (the console's
            // settings form): cpt.settings-check-request/1 in, cpt.settings-check/1 out.
            let mut input = String::new();
            std::io::stdin().take(1 << 20).read_to_string(&mut input)?;
            let request: Value = serde_json::from_str(&input).map_err(|e| format!("not a cpt.settings-check-request/1: {e}"))?;
            if request["schema"] != "cpt.settings-check-request/1" {
                return Err("not a cpt.settings-check-request/1".into());
            }
            let problems = check_settings(&request["settings"]);
            println!("{}", json!({ "schema": "cpt.settings-check/1", "ok": problems.is_empty(), "problems": problems }));
            return Ok(());
        }
        [flag, exe, verb, provider] if flag == "--settings" && verb == "transcribe-utterance" => {
            // A short instruction a person spoke (the console's push-to-talk): a 16 kHz mono
            // PCM16 WAV on standard input, transcribed by a provider of voice.toml.
            let settings = Cpt::new(exe).extension_settings("voice")?;
            let mut wav = Vec::new();
            std::io::stdin().take(UTTERANCE_MAX_BYTES as u64 + 1).read_to_end(&mut wav)?;
            println!("{}", utterance(&settings, provider, &wav)?);
            return Ok(());
        }
        [flag, exe, verb, provider, contract] if flag == "--settings" && verb == "provide" => {
            // For another extension's program, as [cpt.provides] of voice.toml lets it.
            match provide::answer(exe, provider, contract, std::io::stdin()) {
                Ok(answer) => println!("{answer}"),
                Err(error) => {
                    let error = error.downcast::<cpt_client::Error>().map_or_else(|other| other.to_string().into(), |e| *e);
                    eprintln!("{}", error.to_json());
                    std::process::exit(error.exit_code().into());
                }
            }
            return Ok(());
        }
        [flag, exe, verb, days] if flag == "--settings" && verb == "transcripts-expire" => {
            let settings = Cpt::new(exe).extension_settings("voice")?;
            let folder = Path::new(Cpt::path_setting(&settings, "folder")?).canonicalize()?;
            let days: u64 = days.parse().map_err(|_| "transcripts-expire takes the days to keep (1 or more)")?;
            println!("{}", serde_json::to_string(&meeting_transcript::expire(&folder, days, std::time::SystemTime::now())?)?);
            return Ok(());
        }
        _ => {}
    }
    let [flag, exe, verb, input, provider, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-voice --settings <absolute-cpt> <transcribe-meeting|transcribe-timeline|transcribe-event|replay-half-duplex|replay-cascade|replay-duplex|replay-translation|live-cascade|live-duplex|live-translation> <relative-input-or-event> <provider> [--event <id>] [--output <relative-wav>] [--play] [--status for live commands] [--events for presentation JSONL] [--prompt-file <txt in the folder> for transcribe-meeting|transcribe-event]\n       cpt-voice --settings <absolute-cpt> transcribe-progress <event-id> <provider> [--prompt-file <txt>] [--window <start> <end>]\n       cpt-voice --settings <absolute-cpt> meeting-memo <event-id> <provider> <history-query>\n       cpt-voice --settings <absolute-cpt> transcripts-expire <days>\n       cpt-voice --settings <absolute-cpt> provide <provider> <cpt.meeting-transcribe/1|cpt.meeting-transcripts-expire/1|cpt.voice-dictate/1>   (the request on stdin)\n       cpt-voice --settings <absolute-cpt> transcribe-utterance <provider>   (a 16 kHz mono WAV of at most 60 s on stdin)\n       cpt-voice check-settings   (cpt.settings-check-request/1 on stdin)".into());
    };
    if flag != "--settings" {
        return Err("expected --settings".into());
    }
    let settings = Cpt::new(exe).extension_settings("voice")?;
    let folder = Path::new(Cpt::path_setting(&settings, "folder")?).canonicalize()?;
    let output = match (verb.as_str(), rest) {
        ("meeting-memo", [query]) => meeting::memo(exe, &settings, &folder, input, provider, query, None)?,
        ("meeting-memo", [query, flag, start, end]) if flag == "--window" => {
            meeting::memo(exe, &settings, &folder, input, provider, query, Some((start.parse()?, end.parse()?)))?
        }
        ("transcribe-meeting", hint @ ([] | [_, _])) => {
            transcribe(&with_hint(&settings, provider, &folder, hint)?, &meeting::recording(&folder, input)?, provider, None)?
        }
        ("transcribe-progress", options) => {
            let (mut hint, mut window) = (&[][..], None);
            let mut rest = options;
            while !rest.is_empty() {
                match rest {
                    [flag, _, more @ ..] if flag == "--prompt-file" && hint.is_empty() => {
                        hint = &rest[..2];
                        rest = more;
                    }
                    [flag, start, end, more @ ..] if flag == "--window" && window.is_none() => {
                        window = Some((start.parse()?, end.parse()?));
                        rest = more;
                    }
                    _ => return Err("transcribe-progress takes --prompt-file <txt> and --window <start> <end>".into()),
                }
            }
            meeting_transcript::progress(exe, &with_hint(&settings, provider, &folder, hint)?, &folder, input, provider, window, None)?
        }
        ("transcribe-timeline", []) => meeting::timeline(&settings, &folder, &meeting::recording(&folder, input)?, provider)?,
        ("transcribe-event", hint @ ([] | [_, _])) => {
            meeting::event(&Cpt::new(exe), &with_hint(&settings, provider, &folder, hint)?, &folder, input, provider)?
        }
        (verb, args)
            if matches!(
                verb,
                "replay-half-duplex" | "replay-cascade" | "replay-duplex" | "replay-translation" | "live-cascade" | "live-duplex" | "live-translation"
            ) =>
        {
            let (event, args) = match args {
                [flag, event, rest @ ..] if flag == "--event" && matches!(verb, "replay-duplex" | "replay-translation") => (Some(event.as_str()), rest),
                _ => (None, args),
            };
            let mut options = args.to_vec();
            let presentation = options.iter().position(|x| x == "--events");
            if let Some(index) = presentation {
                if verb == "replay-half-duplex" {
                    return Err("--events requires a streaming voice command".into());
                }
                options.remove(index);
            }
            if verb.starts_with("live-") {
                use std::io::IsTerminal;
                let flag = options.iter().position(|arg| arg == "--status");
                if let Some(index) = flag {
                    options.remove(index);
                }
                let _ = STATUS.set(flag.is_some() || std::io::stderr().is_terminal());
            }
            let args = options.as_slice();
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
                    if path.components().count() != 1 || path.file_name().is_none() || path.extension().and_then(|ext| ext.to_str()) != Some("wav") {
                        return Err("output must be a WAV filename in the configured folder".into());
                    }
                    Some(folder.join(path))
                }
                _ => return Err("expected --output <wav-filename>".into()),
            };
            if presentation.is_some() {
                events::start();
            }
            if let Some(mode) = verb.strip_prefix("live-") {
                stream::run(mode, &settings, stream::Source::Device { cpt: exe, event: input, play }, provider, output.as_deref())?
            } else {
                let input = meeting::recording(&folder, input)?;
                if verb == "replay-half-duplex" {
                    cascade::replay(&settings, &input, provider, output.as_deref())?
                } else {
                    stream::run(&verb["replay-".len()..], &settings, stream::Source::Recording { path: &input, cpt: exe, event }, provider, output.as_deref())?
                }
            }
        }
        _ => return Err("unknown voice command or unexpected arguments".into()),
    };
    if events::enabled() {
        events::finish()?;
    } else {
        println!("{output}");
    }
    Ok(())
}

/// The longest utterance `transcribe-utterance` takes: an instruction, not a meeting.
const UTTERANCE_MAX_SECONDS: u32 = 60;
/// Its WAV: 60 s of 16 kHz mono PCM16 and a header.
const UTTERANCE_MAX_BYTES: usize = (SAMPLE_RATE * 2 * UTTERANCE_MAX_SECONDS) as usize + 4096;

/// Transcribe one short mono utterance (`cpt.voice-utterance/1`). The audio is written only
/// to a private scratch folder, removed when this returns; what comes back is its text,
/// with the hash of its samples (not the samples).
fn utterance(settings: &Value, provider: &str, wav: &[u8]) -> Result<Value> {
    if wav.len() > UTTERANCE_MAX_BYTES {
        return Err(format!("an utterance is at most {UTTERANCE_MAX_SECONDS} seconds").into());
    }
    let mut reader = WavReader::new(std::io::Cursor::new(wav)).map_err(|_| "expected a WAV file")?;
    let spec = audio::MONO;
    if reader.spec() != spec || reader.duration() == 0 || reader.duration() > SAMPLE_RATE * UTTERANCE_MAX_SECONDS {
        return Err(format!("expected a nonempty 16 kHz mono PCM16 utterance of at most {UTTERANCE_MAX_SECONDS} seconds").into());
    }
    let duration_ms = (u64::from(reader.duration()) * 1000).div_ceil(u64::from(SAMPLE_RATE));
    let builder = tempfile::Builder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = builder;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
        builder
    };
    let scratch = builder.tempdir()?;
    let path = scratch.path().join("utterance.wav");
    let mut hash = Sha256::new();
    {
        let mut w = WavWriter::create(&path, spec)?;
        for sample in reader.samples::<i16>() {
            let x = sample?;
            hash.update(x.to_le_bytes());
            w.write_sample(x)?;
        }
        w.finalize()?;
    }
    let stt = Stt::new(&settings["providers"][provider])?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let segments = runtime.block_on(stt.run(&path, "microphone"))?;
    let text = segments.iter().map(|s| s.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    Ok(json!({
        "schema": "cpt.voice-utterance/1",
        "provider": provider, "model": stt.model, "language": stt.language,
        "duration_ms": duration_ms,
        "pcm_sha256": hash.finish_hex(),
        "text": text,
    }))
}

/// The most bytes of a meeting's hint (its glossary's words) given to whisper.cpp: Whisper
/// reads only the last couple of hundred tokens of a prompt, and a long one invites it to
/// repeat the words instead of hearing them.
const HINT_MAX: usize = 1024;
/// The most bytes of the whole prompt (the provider's initial_prompt and the hint).
const PROMPT_MAX: usize = 4096;

/// `s` cut to at most `max` bytes, at a character's boundary.
fn cut(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The settings with this meeting's hint (`--prompt-file <name>`: a .txt file in the Voice
/// folder, e.g. the meeting-minutes kit's meeting-hint.py output) added to the provider's
/// initial_prompt: whitespace folded, at most [`HINT_MAX`] bytes, the whole at most
/// [`PROMPT_MAX`]. Only whisper-cpp takes a prompt; another adapter refuses it.
fn with_hint(settings: &Value, provider: &str, folder: &Path, hint: &[String]) -> Result<Value> {
    let [flag, name] = hint else { return Ok(settings.clone()) };
    if flag != "--prompt-file" {
        return Err("expected --prompt-file <txt filename in the configured folder>".into());
    }
    let path = Path::new(name);
    if path.components().count() != 1 || path.extension().and_then(|e| e.to_str()) != Some("txt") {
        return Err("--prompt-file must be a .txt filename in the configured folder".into());
    }
    let file = std::fs::File::open(folder.join(path))?;
    let raw = cpt_client::files::read_at_most(file, 64 * 1024).map_err(|e| {
        if cpt_client::files::too_large(&e).is_some() {
            "the prompt file is larger than 64 KiB or not text".into()
        } else {
            e.to_string()
        }
    })?;
    if raw.contains(&0) {
        return Err("the prompt file is larger than 64 KiB or not text".into());
    }
    let text = String::from_utf8(raw).map_err(|_| "the prompt file is not UTF-8")?;
    let folded = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let hint = cut(&folded, HINT_MAX).trim();
    let mut out = settings.clone();
    let p = out["providers"].get_mut(provider).filter(|p| p.is_object()).ok_or("no such voice provider")?;
    if hint.is_empty() {
        return Ok(out);
    }
    if p["adapter"] != "whisper-cpp" {
        return Err("--prompt-file requires a whisper-cpp provider".into());
    }
    let prompt = match p.get("initial_prompt").and_then(Value::as_str) {
        Some(initial) => {
            let room = PROMPT_MAX.saturating_sub(initial.len() + 1);
            format!("{initial} {}", cut(hint, room)).trim().to_owned()
        }
        None => hint.to_owned(),
    };
    p["initial_prompt"] = Value::from(prompt);
    Ok(out)
}

fn check_problem(out: &mut Vec<Value>, key: &str, message: String) {
    out.push(json!({ "key": key, "message": message }));
}

fn check_worker(config: &Value, key: &str, out: &mut Vec<Value>) {
    if !config.is_object() {
        check_problem(out, key, "a table with command and model".into());
    } else if let Err(e) = workers::Worker::new(config) {
        check_problem(out, key, e.to_string());
    }
}

fn check_provider_reference(settings: &Value, profile: &Value, key: &str, out: &mut Vec<Value>) {
    match profile.get("stt").and_then(Value::as_str) {
        Some(provider) if settings["providers"].get(provider).is_some_and(Value::is_object) => {}
        _ => check_problem(out, key, "the name of a configured provider".into()),
    }
}

/// What does not hold in voice.toml's values (as JSON): the same checks its commands make
/// when they read it, each `{key, message}`.
fn check_settings(settings: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if !settings.is_object() {
        check_problem(&mut out, "", "voice.toml is a table".into());
        return out;
    }
    if settings.get("folder").is_some() {
        if let Err(e) = Cpt::path_setting(settings, "folder") {
            check_problem(&mut out, "folder", e.to_string());
        }
    }
    if let Some(v) = settings.get("meeting_trim_padding_ms") {
        if v.as_u64().is_none_or(|ms| ms > 2000) {
            check_problem(&mut out, "meeting_trim_padding_ms", "an integer from 0 to 2000".into());
        }
    }
    match settings.get("providers") {
        None => {}
        Some(Value::Object(providers)) => {
            for (name, provider) in providers {
                if let Err(e) = Stt::new(provider) {
                    check_problem(&mut out, &format!("providers.{name}"), e.to_string());
                }
            }
        }
        Some(_) => check_problem(&mut out, "providers", "a table of named providers".into()),
    }
    if let Some(summary) = settings.get("meeting_summary") {
        if let Err(error) = meeting_summary::settings(summary) {
            check_problem(&mut out, "meeting_summary", error.to_string());
        }
    }
    match settings.get("cascade") {
        None => {}
        Some(Value::Object(profiles)) => {
            for (name, profile) in profiles {
                let prefix = format!("cascade.{name}");
                if !profile.is_object() {
                    check_problem(&mut out, &prefix, "a table of cascade settings".into());
                    continue;
                }
                check_provider_reference(settings, profile, &format!("{prefix}.stt"), &mut out);
                check_worker(&profile["reasoning"], &format!("{prefix}.reasoning"), &mut out);
                check_worker(&profile["tts"], &format!("{prefix}.tts"), &mut out);
                if let Err(e) = audio::VoiceActivity::from_settings(profile) {
                    check_problem(&mut out, &prefix, e.to_string());
                }
                if let Err(e) = audio::pre_roll_ms(profile) {
                    check_problem(&mut out, &format!("{prefix}.pre_roll_ms"), e.to_string());
                }
                if let Err(e) = audio::end_silence_ms(profile) {
                    check_problem(&mut out, &format!("{prefix}.end_silence_ms"), e.to_string());
                }
                if let Err(e) = cascade::response_timeout_setting(profile) {
                    check_problem(&mut out, &format!("{prefix}.response_timeout_seconds"), e.to_string());
                }
                if let Err(e) = cascade::transcription_timeout_setting(profile) {
                    check_problem(&mut out, &format!("{prefix}.transcription_timeout_seconds"), e.to_string());
                }
            }
        }
        Some(_) => check_problem(&mut out, "cascade", "a table of named cascade profiles".into()),
    }
    match settings.get("translation") {
        None => {}
        Some(Value::Object(profiles)) => {
            for (name, profile) in profiles {
                let prefix = format!("translation.{name}");
                if !profile.is_object() {
                    check_problem(&mut out, &prefix, "a table of translation settings".into());
                    continue;
                }
                check_provider_reference(settings, profile, &format!("{prefix}.stt"), &mut out);
                check_worker(&profile["tts"], &format!("{prefix}.tts"), &mut out);
                if let Some(translator) = profile.get("translator") {
                    check_worker(translator, &format!("{prefix}.translator"), &mut out);
                } else if let Some(stt) = profile["stt"].as_str().and_then(|id| Stt::new(&settings["providers"][id]).ok()) {
                    if let Err(e) = translation_live::validate_direct_stt(&stt) {
                        check_problem(&mut out, &format!("{prefix}.stt"), e.to_string());
                    }
                }
                if let Err(e) = translation_live::include_source_text_setting(profile, profile.get("translator").is_some()) {
                    check_problem(&mut out, &format!("{prefix}.include_source_text"), e.to_string());
                }
                if let Err(e) = audio::VoiceActivity::from_settings(profile) {
                    check_problem(&mut out, &prefix, e.to_string());
                }
                if let Err(e) = translation_live::validate_window(profile) {
                    check_problem(&mut out, &prefix, e.to_string());
                }
                if let Err(e) = translation_live::processing_timeout_setting(profile) {
                    check_problem(&mut out, &format!("{prefix}.processing_timeout_seconds"), e.to_string());
                }
            }
        }
        Some(_) => check_problem(&mut out, "translation", "a table of named translation profiles".into()),
    }
    if let Some(streams) = settings["streams"].as_object() {
        for (id, stream) in streams {
            let Some(name) = stream["translation_profile"].as_str() else { continue };
            let profile = &settings["translation"][name];
            if profile.is_object() && profile.get("translator").is_none() {
                if let Err(e) = required(stream, "target_language").and_then(translation_live::validate_direct_target) {
                    check_problem(&mut out, &format!("streams.{id}.target_language"), e.to_string());
                }
            }
        }
    }
    out
}

struct Stt<'a> {
    command: &'a str,
    weights: Option<&'a str>,
    initial_prompt: Option<&'a str>,
    model: &'a str,
    language: &'a str,
    timeout: Duration,
    /// Whisper's English translation of the audio (`-tr`, from `language`) instead of its
    /// transcription. whisper-cpp only.
    translate: bool,
    /// What of the environment it is given besides [`WORKER_ENV`].
    env: Vec<String>,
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
            Some(_) if weights.is_none() => return Err("initial_prompt requires whisper-cpp".into()),
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|prompt| !prompt.trim().is_empty() && prompt.len() <= 4096 && !prompt.contains('\0'))
                    .ok_or("initial_prompt must be nonempty text of at most 4096 bytes")?,
            ),
        };
        let model = required(config, "model")?;
        let language = required(config, "language")?;
        let seconds = match config.get("timeout_seconds") {
            None => 600,
            Some(value) => value.as_u64().filter(|n| (1..=3600).contains(n)).ok_or("timeout_seconds must be between 1 and 3600")?,
        };
        Ok(Self { command, weights, initial_prompt, model, language, timeout: Duration::from_secs(seconds), translate: false, env: worker_env(config)? })
    }

    async fn translate_to_english(&self, wav: &Path) -> Result<Vec<Segment>> {
        let weights = self.weights.ok_or("local translation needs a whisper-cpp profile")?;
        self.transcribe_whisper(weights, wav, "translation", true).await
    }

    async fn transcribe_whisper(&self, weights: &str, wav: &Path, track: &str, translate: bool) -> Result<Vec<Segment>> {
        let prefix = wav.with_extension("");
        let mut command = worker(self.command, &self.env);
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
        if !tokio::time::timeout(self.timeout, child.wait()).await.map_err(|_| format!("whisper.cpp timed out on {track}"))??.success() {
            return Err(format!("whisper.cpp failed on {track}").into());
        }

        let file = std::fs::File::open(prefix.with_extension("json"))?;
        let output = cpt_client::files::read_at_most(file, MAX_RESPONSE as u64).map_err(|e| {
            if cpt_client::files::too_large(&e).is_some() {
                "whisper.cpp response exceeded 4 MiB".into()
            } else {
                e.to_string()
            }
        })?;
        let transcript: WhisperTranscript = serde_json::from_slice(&output).map_err(|_| format!("invalid whisper.cpp JSON on {track}"))?;
        normalize_whisper(transcript)
    }

    async fn run(&self, wav: &Path, track: &str) -> Result<Vec<Segment>> {
        if self.translate {
            return self.translate_to_english(wav).await;
        }
        match self.weights {
            Some(weights) => self.transcribe_whisper(weights, wav, track, false).await,
            None => transcribe_worker(self.command, self.model, self.language, wav, track, self.timeout, &self.env).await,
        }
    }
}

fn transcribe(settings: &Value, input: &Path, provider: &str, vad: Option<u16>) -> Result<Value> {
    transcribe_recording(settings, Recording::Stereo(input), provider, vad)
}

/// A meeting recording: one stereo WAV (left microphone, right playback), or one mono WAV
/// per track (cpt's `tracks = "split"`: microphone, loopback).
enum Recording<'a> {
    Stereo(&'a Path),
    Split([&'a Path; 2]),
}

fn transcribe_recording(settings: &Value, input: Recording, provider: &str, vad: Option<u16>) -> Result<Value> {
    transcribe_recording_as(settings, input, provider, vad, false)
}

/// [`transcribe_recording`], or with `translate` its English translation (whisper-cpp's
/// `-tr` from the provider's language; another adapter refuses it).
fn transcribe_recording_as(settings: &Value, input: Recording, provider: &str, vad: Option<u16>, translate: bool) -> Result<Value> {
    let mut stt = Stt::new(&settings["providers"][provider])?;
    stt.translate = translate;
    let padding = settings
        .get("meeting_trim_padding_ms")
        .map(|value| value.as_u64().filter(|ms| *ms <= 2000).ok_or("meeting_trim_padding_ms must be an integer from 0 to 2000"))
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
    let (duration_ms, pcm_sha256) = match input {
        Recording::Stereo(input) => split(input, [&mic, &playback])?,
        Recording::Split(tracks) => copy_tracks(tracks, [&mic, &playback])?,
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut tracks = Vec::with_capacity(TRACKS.len());
    for (track, wav) in TRACKS.into_iter().zip([mic, playback]) {
        let activity = vad.map(|threshold| meeting::activity(&wav, audio::VoiceActivity::Peak(threshold))).transpose()?;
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
        "language": if translate { "en" } else { stt.language },
        "tracks": tracks,
    }))
}

#[cfg(test)]
mod worker_env_tests {
    // The worker is /usr/bin/env: Unix only.
    #[cfg(unix)]
    #[test]
    fn a_worker_sees_only_the_environment_it_needs() {
        // SAFETY: tests of this module set no variable another test reads.
        unsafe {
            std::env::set_var(cpt_client::env::CONSOLE_GRANT, "g-secret");
            std::env::set_var("CPT_VOICE_TEST_KEY", "k");
        }
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let out = runtime.block_on(async { super::worker("/usr/bin/env", &["CPT_VOICE_TEST_KEY".to_owned()]).output().await }).unwrap();
        let env = String::from_utf8_lossy(&out.stdout);
        assert!(!env.contains(cpt_client::env::CONSOLE_GRANT), "{env}");
        // What its setting names (env = [...]) is passed too.
        assert!(env.contains("CPT_VOICE_TEST_KEY=k"), "{env}");
        assert!(env.lines().all(|l| l.starts_with("CPT_VOICE_TEST_KEY=") || super::WORKER_ENV.iter().any(|n| l.starts_with(&format!("{n}=")))), "{env}");
        assert!(super::worker_env(&serde_json::json!({"env": ["lower"]})).is_err());
        assert_eq!(super::worker_env(&serde_json::json!({"env": ["OPENAI_API_KEY"]})).unwrap(), ["OPENAI_API_KEY"]);
    }
}

#[cfg(test)]
mod whisper_tests {
    use super::*;

    /// A stub whisper.cpp: it notes its arguments and answers one segment.
    #[cfg(unix)]
    fn stub(dir: &Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("whisper-stub");
        let script = format!(
            "#!/bin/sh\nprev=\"\"; out=\"\"\nfor a in \"$@\"; do [ \"$prev\" = \"-of\" ] && out=\"$a\"; prev=\"$a\"; done\n\
             printf '%s\\n' \"$@\" >> {}\nprintf '{{\"transcription\":[{{\"offsets\":{{\"from\":0,\"to\":500}},\"text\":\"はい\"}}]}}' > \"$out.json\"\n",
            dir.join("args.txt").display()
        );
        let _ = std::fs::remove_file(&exe);
        cpt_client::pinned::write_program(&exe, &mut script.as_bytes()).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }

    fn stereo(path: &Path) {
        let spec = WavSpec { channels: 2, ..audio::MONO };
        let mut w = WavWriter::create(path, spec).unwrap();
        for _ in 0..SAMPLE_RATE * 2 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
    }

    fn mono(path: &Path, value: i16) {
        let spec = audio::MONO;
        let mut w = WavWriter::create(path, spec).unwrap();
        // One second, as long as `stereo`'s.
        for _ in 0..SAMPLE_RATE {
            w.write_sample(value).unwrap();
        }
        w.finalize().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_kept_as_one_file_per_track_is_transcribed_per_track() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().canonicalize().unwrap();
        let exe = stub(&dir);
        std::fs::write(dir.join("weights.bin"), b"w").unwrap();
        let settings = json!({ "providers": { "local": { "adapter": "whisper-cpp", "command": exe, "weights": dir.join("weights.bin"),
                                                         "model": "large-v3-turbo", "language": "ja" } } });
        let (mic, loopback, both) = (dir.join("m-mic.wav"), dir.join("m-loopback.wav"), dir.join("m.wav"));
        mono(&mic, 0);
        mono(&loopback, 0);
        stereo(&both);
        let split = transcribe_recording(&settings, Recording::Split([&mic, &loopback]), "local", None).unwrap();
        let tracks: Vec<&str> = split["tracks"].as_array().unwrap().iter().map(|t| t["track"].as_str().unwrap()).collect();
        assert_eq!(tracks, ["microphone", "playback"]);
        // The same PCM as the stereo recording of the same silence, and as long.
        let stereo = transcribe(&settings, &both, "local", None).unwrap();
        assert_eq!((&split["source_pcm_sha256"], &split["duration_ms"]), (&stereo["source_pcm_sha256"], &stereo["duration_ms"]));
        // Tracks of different lengths, or a stereo file for a track, are refused.
        let short = dir.join("short.wav");
        let spec = audio::MONO;
        let mut w = WavWriter::create(&short, spec).unwrap();
        w.write_sample(0i16).unwrap();
        w.finalize().unwrap();
        assert!(transcribe_recording(&settings, Recording::Split([&mic, &short]), "local", None).is_err());
        assert!(transcribe_recording(&settings, Recording::Split([&mic, &both]), "local", None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_meeting_s_glossary_hint_reaches_whisper_and_is_capped() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().canonicalize().unwrap();
        let exe = stub(&dir);
        std::fs::write(dir.join("weights.bin"), b"w").unwrap();
        let settings = json!({ "providers": { "local": { "adapter": "whisper-cpp", "command": exe, "weights": dir.join("weights.bin"),
                                                         "model": "large-v3-turbo", "language": "ja", "initial_prompt": "会議の録音です。" } } });
        // A glossary far longer than a prompt should be.
        let long = format!("山田 星野 プロジェクト青葉 {}", "用語 ".repeat(2000));
        std::fs::write(dir.join("hint-w1.txt"), &long).unwrap();
        let s = with_hint(&settings, "local", &dir, &["--prompt-file".into(), "hint-w1.txt".into()]).unwrap();
        let wav = dir.join("m.wav");
        stereo(&wav);
        transcribe(&s, &wav, "local", None).unwrap();
        let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        let prompt = lines[lines.iter().position(|l| *l == "--prompt").expect("whisper got a prompt") + 1];
        assert!(prompt.starts_with("会議の録音です。 山田 星野 プロジェクト青葉"), "{prompt}");
        assert!(prompt.len() <= "会議の録音です。".len() + 1 + HINT_MAX, "{}", prompt.len());
        // Without a hint, whisper gets the provider's prompt only.
        assert_eq!(with_hint(&settings, "local", &dir, &[]).unwrap(), settings);
    }

    #[test]
    fn a_hint_is_refused_outside_the_folder_or_for_a_provider_that_takes_no_prompt() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().canonicalize().unwrap();
        std::fs::write(dir.join("hint.txt"), "山田").unwrap();
        let worker = json!({ "providers": { "w": { "command": "/bin/false", "model": "m", "language": "ja" } } });
        let hint = |name: &str| vec!["--prompt-file".to_owned(), name.to_owned()];
        assert!(with_hint(&worker, "w", &dir, &hint("hint.txt")).unwrap_err().to_string().contains("whisper-cpp"));
        assert!(with_hint(&worker, "w", &dir, &hint("../hint.txt")).is_err());
        assert!(with_hint(&worker, "w", &dir, &hint("hint.json")).is_err());
    }

    #[test]
    fn meeting_summary_checks_legacy_and_local_selection() {
        let bin = std::env::current_exe().unwrap();
        let mut settings = json!({"meeting_summary":{"command":bin,"model":"system","language":"ja"}});
        assert!(check_settings(&settings).is_empty());
        settings["meeting_summary"]["local_providers"] = json!([bin]);
        assert_eq!(check_settings(&settings)[0]["key"], "meeting_summary");
        settings["meeting_summary"]["model"] = json!("auto");
        assert!(check_settings(&settings).is_empty());
        for invalid in [json!([]), json!(["relative"]), json!([bin, bin, bin, bin, bin])] {
            settings["meeting_summary"]["local_providers"] = invalid;
            assert!(!check_settings(&settings).is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn its_settings_are_checked_as_its_commands_read_them() {
        let ok = json!({ "folder": "/rec", "providers": { "local": { "adapter": "whisper-cpp", "command": "/bin/w", "weights": "/w.bin", "model": "small", "language": "ja" } } });
        assert!(check_settings(&ok).is_empty());
        let bad = json!({ "folder": "rec", "meeting_trim_padding_ms": 5000,
                          "providers": { "a": { "command": "/bin/w", "model": "m" }, "b": { "adapter": "whisper-cpp", "command": "/bin/w", "model": "m", "language": "ja" } } });
        let keys: Vec<String> = check_settings(&bad).iter().map(|p| p["key"].as_str().unwrap().to_owned()).collect();
        assert_eq!(keys, ["folder", "meeting_trim_padding_ms", "providers.a", "providers.b"]);
        assert_eq!(check_settings(&json!({ "providers": [] }))[0]["key"], "providers");
    }

    #[cfg(unix)]
    #[test]
    fn conversation_and_translation_settings_are_checked_before_they_are_saved() {
        let provider = json!({ "command": "/bin/stt", "model": "small", "language": "ja" });
        let reasoning = json!({ "command": "/bin/reason", "model": "chat" });
        let tts = json!({ "command": "/bin/tts", "model": "voice", "persistent": true });
        let mut ok = json!({
            "providers": { "local": provider },
            "cascade": { "local": {
                "stt": "local", "vad_peak": 100, "end_silence_ms": 500,
                "response_timeout_seconds": 45, "transcription_timeout_seconds": 8,
                "reasoning": reasoning, "tts": tts,
            } },
            "translation": { "local": {
                "stt": "local", "vad_peak": 100, "window_ms": 2000, "processing_timeout_seconds": 20,
                "translator": { "command": "/bin/translate", "model": "translate" },
                "tts": { "command": "/bin/tts", "model": "voice" },
            } },
        });
        assert!(check_settings(&ok).is_empty(), "{:?}", check_settings(&ok));
        ok["translation"]["local"].as_object_mut().unwrap().remove("translator");
        assert_eq!(check_settings(&ok)[0]["key"], "translation.local.stt");
        ok["providers"]["local"]["adapter"] = json!("whisper-cpp");
        ok["providers"]["local"]["weights"] = json!("/models/small.bin");
        ok["streams"] = json!({"direct":{"translation_profile":"local","target_language":"ja"}});
        assert_eq!(check_settings(&ok)[0]["key"], "streams.direct.target_language");
        ok["streams"]["direct"]["target_language"] = json!("en");
        assert!(check_settings(&ok).is_empty());

        let bad = json!({
            "providers": { "local": { "command": "/bin/stt", "model": "small", "language": "ja" } },
            "cascade": { "bad": {
                "stt": "missing", "vad_peak": 100, "vad_rms": 100, "end_silence_ms": 99, "pre_roll_ms": 1001,
                "response_timeout_seconds": 0, "transcription_timeout_seconds": 121,
                "reasoning": { "command": "/bin/reason", "model": "chat", "persistent": "yes" },
                "tts": { "command": "relative-tts", "model": "voice" },
            } },
            "translation": { "bad": {
                "stt": "missing", "vad_peak": 100, "vad_rms": 100, "window_ms": 999,
                "include_source_text": "yes", "processing_timeout_seconds": 0,
                "tts": { "command": "/bin/tts", "model": "voice", "persistent": "yes" },
                "translator": { "command": "/bin/translate", "model": "translator", "history_turns": 17 },
            } },
        });
        let keys: Vec<String> = check_settings(&bad).iter().map(|problem| problem["key"].as_str().unwrap().to_owned()).collect();
        assert_eq!(
            keys,
            [
                "cascade.bad.stt",
                "cascade.bad.reasoning",
                "cascade.bad.tts",
                "cascade.bad",
                "cascade.bad.pre_roll_ms",
                "cascade.bad.end_silence_ms",
                "cascade.bad.response_timeout_seconds",
                "cascade.bad.transcription_timeout_seconds",
                "translation.bad.stt",
                "translation.bad.tts",
                "translation.bad.translator",
                "translation.bad.include_source_text",
                "translation.bad",
                "translation.bad",
                "translation.bad.processing_timeout_seconds",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_spoken_instruction_becomes_text_and_its_audio_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let exe = stub(dir.path());
        let settings = json!({ "providers": { "local": { "adapter": "whisper-cpp", "command": exe, "weights": dir.path().join("weights.bin"), "model": "small", "language": "ja" } } });
        let wav = dir.path().join("u.wav");
        mono(&wav, 3);
        let bytes = std::fs::read(&wav).unwrap();
        let v = utterance(&settings, "local", &bytes).unwrap();
        assert_eq!((v["schema"].as_str(), v["text"].as_str(), v["duration_ms"].as_u64()), (Some("cpt.voice-utterance/1"), Some("はい"), Some(1000)));
        // The scratch copy the stub was given is gone.
        let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        let given = args.lines().skip_while(|l| *l != "-f").nth(1).unwrap();
        assert!(!Path::new(given).exists(), "{given} was kept");
        // Refused: stereo, too long, not a WAV.
        let st = dir.path().join("s.wav");
        stereo(&st);
        assert!(utterance(&settings, "local", &std::fs::read(&st).unwrap()).is_err());
        assert!(utterance(&settings, "local", &vec![0u8; UTTERANCE_MAX_BYTES + 1]).is_err());
        assert!(utterance(&settings, "local", b"not a wav").is_err());
    }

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
