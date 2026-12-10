//! A meeting's transcript, kept up as it is recorded (`transcribe-progress`): each closed
//! segment cpt verified is transcribed once per language and added to the meeting's
//! transcript files in the Voice folder, so the transcript is ready when the meeting ends.
//!
//! - `<event>-<start>-transcript.json`: what was transcribed, per segment (keyed by the
//!   segment's SHA-256) and language. The raw transcripts are rendered from it, so a run that
//!   stopped half-way resumes where it stopped and never adds a segment twice.
//! - `<event>-<start>-transcript.<lang>.md`: the raw transcript (the record), one line per
//!   utterance, `[HH:MM:SS] mic|loopback: text`, the time of day it was said.
//! - `<event>-<start>-transcript.<lang>.clean.md`: the same lines without fillers and
//!   recognizer artifacts (see [`Cleaner`]). Derived from the raw lines, never the other way.

use super::meeting::{closed_segments, recording_evidence, transcribe_intervals, vad_peak, Capture, Timeline};
use super::{Cpt, Result, MAX_RESPONSE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::Path;

/// The most bytes of a meeting's transcript record.
const MAX_STATE: usize = 8 * 1024 * 1024;
/// The most fillers a compartment's definitions may add.
const MAX_FILLERS: usize = 256;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Line {
    /// `mic` (left, the microphone) or `loopback` (right, what the computer played).
    pub(super) track: String,
    /// Milliseconds from the meeting's start.
    pub(super) start_ms: u64,
    pub(super) end_ms: u64,
    pub(super) text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Done {
    /// The segment's SHA-256 (of its stereo file, or `<mic>+<loopback>` of its track files).
    key: String,
    /// Milliseconds from the meeting's start to the segment's capture.
    start_ms: u64,
    language: String,
    lines: Vec<Line>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: String,
    event: String,
    start_unix: u64,
    segments: Vec<Done>,
}

/// Remove the transcripts (`<event>-<start>-transcript.json`, `.<lang>.md`, `.<lang>.clean.md`
/// and their lock) last written more than `days` ago from the Voice folder: the person's
/// `keep_days` of media.toml, as the meeting tick passes it. Only plain files.
pub fn expire(folder: &Path, days: u64, now: std::time::SystemTime) -> Result<Value> {
    if days == 0 {
        return Err("transcripts-expire takes the days to keep (1 or more)".into());
    }
    let before = now - std::time::Duration::from_secs(days.saturating_mul(86_400));
    let mut removed = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let transcript = name.ends_with("-transcript.json") || name.ends_with("-transcript.lock") || (name.contains("-transcript.") && name.ends_with(".md"));
        let meta = entry.path().symlink_metadata()?;
        if !transcript || !meta.is_file() || meta.modified()? >= before {
            continue;
        }
        // A lock's time never changes while a run holds it: a held lock stays. One taken here
        // is removed only if the name is still that file: another expire may have removed it
        // since it was opened, and a run made a new one there that it holds.
        let _held = if name.ends_with("-transcript.lock") {
            let lock = std::fs::OpenOptions::new().write(true).open(entry.path())?;
            match lock.try_lock() {
                Ok(()) if names(&entry.path(), &lock)? => Some(lock),
                Ok(()) | Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            }
        } else {
            None
        };
        std::fs::remove_file(entry.path())?;
        removed.push(name);
    }
    removed.sort();
    Ok(json!({"schema":"cpt.meeting-transcripts-expired/1","keep_days":days,"removed":removed}))
}

/// Whether `path` still names the open file `file` (not a file made there since it was opened).
fn names(path: &Path, file: &std::fs::File) -> Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let now = match path.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        let open = file.metadata()?;
        Ok(now.dev() == open.dev() && now.ino() == open.ino())
    }
    // Elsewhere an open file is not removed from under its name.
    #[cfg(not(unix))]
    {
        let _ = (path, file);
        Ok(true)
    }
}

const STATE_SCHEMA: &str = "cpt.meeting-transcript-progress-state/1";

/// `[meeting_transcript]` of ext/voice.toml.
struct Config {
    /// The recording's language first (the provider's), then `en` (Whisper's translation).
    languages: Vec<String>,
    offset_minutes: i64,
}

fn config(settings: &Value, provider: &str) -> Result<Config> {
    let table = settings
        .get("meeting_transcript")
        .filter(|t| t.is_object())
        .ok_or("transcribe-progress needs [meeting_transcript] in ext/voice.toml (utc_offset_minutes, languages)")?;
    if let Some(key) = table.as_object().into_iter().flatten().map(|(k, _)| k).find(|k| !matches!(k.as_str(), "utc_offset_minutes" | "languages")) {
        return Err(format!("[meeting_transcript] has no key {key}").into());
    }
    let offset_minutes = table["utc_offset_minutes"]
        .as_i64()
        .filter(|m| (-720..=840).contains(m))
        .ok_or("[meeting_transcript] utc_offset_minutes: the local time's offset from UTC in minutes, -720 to 840 (540 in Japan)")?;
    let p = &settings["providers"][provider];
    let source = p["language"].as_str().ok_or("no such voice provider, or it has no language")?;
    let languages: Vec<String> = match table.get("languages") {
        None => vec![source.to_owned()],
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| "[meeting_transcript] languages is a list of language codes")?,
    };
    let unique: BTreeSet<&String> = languages.iter().collect();
    if !(1..=2).contains(&languages.len()) || unique.len() != languages.len() || languages[0] != source {
        return Err(format!("[meeting_transcript] languages: the provider's language ({source}) first, and at most one more (en)").into());
    }
    if let Some(other) = languages.get(1) {
        // Whisper translates into English only, from the language it hears.
        if other != "en" || p["adapter"] != "whisper-cpp" {
            return Err("[meeting_transcript] languages: the second language can only be en, by a whisper-cpp provider (its translation)".into());
        }
    }
    Ok(Config { languages, offset_minutes })
}

/// The fillers the compartment's `cpt.glossary/1` and `cpt.minutes-format/1` definitions add
/// (their optional `fillers`), read through `cpt def` as any program outside a session does.
pub(super) fn compartment_fillers(cpt: &Cpt, folder: &Path, compartment: &str) -> Result<Vec<String>> {
    let cpt = cpt.clone().in_dir(folder);
    let mut out = Vec::new();
    for kind in ["cpt.glossary/1", "cpt.minutes-format/1"] {
        let list = cpt.call_bounded(&["def", "list", compartment, "--type", kind], "cpt.def-list/1", MAX_RESPONSE)?;
        if !list.held {
            return Err(format!("cpt def list {compartment} did not answer").into());
        }
        for item in list.value["items"].as_array().ok_or("cpt.def-list/1 without items")? {
            // A definition cpt cannot read is shown with its reason elsewhere (cpt def list).
            if !item["error"].is_null() || item["type"] != kind {
                continue;
            }
            let name = item["name"].as_str().ok_or("definition without a name")?;
            let def = cpt.call_bounded(&["def", "show", compartment, kind, name], "cpt.def-show/1", MAX_RESPONSE)?;
            let Some(list) = def.value["content"].get("fillers") else { continue };
            let words: Vec<String> = serde_json::from_value(list.clone()).map_err(|_| format!("{kind} {name}: fillers is a list of words"))?;
            for word in words {
                let n = word.trim().chars().count();
                if n == 0 || n > 32 || word.chars().any(char::is_control) {
                    return Err(format!("{kind} {name}: a filler is 1–32 characters of text").into());
                }
                out.push(word.trim().to_owned());
            }
        }
    }
    if out.len() > MAX_FILLERS {
        return Err(format!("the compartment's definitions list more than {MAX_FILLERS} fillers").into());
    }
    Ok(out)
}

/// Transcribe the closed segments of `event` not yet transcribed, and write its transcripts.
/// With `window`, cpt's evidence must be of that occurrence (start and end).
pub(super) fn progress(exe: &str, settings: &Value, folder: &Path, event: &str, provider: &str, window: Option<(u64, u64)>) -> Result<Value> {
    // Checked before cpt is asked: a misconfiguration says so before anything is read.
    config(settings, provider)?;
    let cpt = Cpt::new(exe);
    let evidence = recording_evidence(&cpt, folder, event)?;
    if let Some((start, end)) = window {
        if evidence["start_unix"] != start || evidence["end_unix"] != end {
            return Err("meeting evidence does not match the scheduled occurrence".into());
        }
    }
    let compartment = evidence["compartment"].as_str().ok_or("missing meeting compartment")?;
    let fillers = compartment_fillers(&cpt, folder, compartment)?;
    progress_with(settings, folder, &evidence, provider, &fillers)
}

fn key_of(capture: &Capture) -> Result<String> {
    let sha = capture.sha256.as_deref().ok_or("segment without its SHA-256")?;
    Ok(match &capture.loopback_sha256 {
        Some(loopback) => format!("{sha}+{loopback}"),
        None => sha.to_owned(),
    })
}

/// Write `bytes` to `name` in `folder` whole (a temporary file renamed over it), unless it
/// already holds them. Never through a link.
fn write_whole(folder: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let path = folder.join(name);
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => return Err(format!("{name} is not a plain file").into()),
        Ok(_) if std::fs::read(&path)? == bytes => return Ok(()),
        _ => {}
    }
    let mut staged = tempfile::NamedTempFile::new_in(folder)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(&path)?;
    Ok(())
}

fn load(folder: &Path, name: &str, event: &str, start_unix: u64) -> Result<State> {
    let path = folder.join(name);
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(State { schema: STATE_SCHEMA.into(), event: event.into(), start_unix, segments: Vec::new() })
        }
        Err(e) => return Err(e.into()),
        Ok(meta) if !meta.is_file() => return Err(format!("{name} is not a plain file").into()),
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)?.take(MAX_STATE as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_STATE {
        return Err(format!("{name} is larger than 8 MiB").into());
    }
    let state: State = serde_json::from_slice(&bytes).map_err(|_| format!("{name} is not a transcript record"))?;
    if state.schema != STATE_SCHEMA || state.event != event || state.start_unix != start_unix {
        return Err(format!("{name} is the record of another meeting").into());
    }
    Ok(state)
}

pub(super) fn progress_with(settings: &Value, folder: &Path, evidence: &Value, provider: &str, fillers: &[String]) -> Result<Value> {
    let config = config(settings, provider)?;
    let cleaner = Cleaner::new(fillers);
    let event = evidence["event"].as_str().ok_or("missing meeting event")?;
    let start_unix = evidence["start_unix"].as_u64().ok_or("event start missing or invalid")?;
    let start_ms = start_unix.checked_mul(1000).ok_or("event start missing or invalid")?;
    let captures = closed_segments(evidence, start_ms)?;
    let vad = vad_peak(settings)?;
    let prefix = format!("{event}-{start_unix}-transcript");
    // One run per meeting at a time (another tick may still be at it); the OS lets go of the
    // lock when a run ends, also when it crashes.
    let lock_path = folder.join(format!("{prefix}.lock"));
    if lock_path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err("the transcript's lock is not a plain file".into());
    }
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path)?;
    // The lock counts only if the name is still the file locked: transcripts-expire may have
    // removed it between the open and the lock, and another run then made and holds a new one.
    match lock.try_lock() {
        Ok(()) if names(&lock_path, &lock)? => {}
        Ok(()) | Err(std::fs::TryLockError::WouldBlock) => return Ok(json!({"schema":"cpt.meeting-transcript-progress/1","event":event,"status":"busy"})),
        Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    let state_name = format!("{prefix}.json");
    let mut state = load(folder, &state_name, event, start_unix)?;
    let mut added = 0usize;
    let mut failure = None;
    'segments: for capture in &captures {
        let key = key_of(capture)?;
        for (index, language) in config.languages.iter().enumerate() {
            if state.segments.iter().any(|d| d.key == key && &d.language == language) {
                continue;
            }
            let manifest = Timeline { schema: "cpt.voice-timeline/1".into(), vad_peak: vad, captures: vec![capture.clone()] };
            // The first language is the recording's own; the second Whisper's English of it.
            let out = match transcribe_intervals(settings, folder, manifest, provider, index > 0) {
                Ok(out) => out,
                Err(error) => {
                    failure = Some(error);
                    break 'segments;
                }
            };
            let mut lines = Vec::new();
            for track in out["captures"][0]["tracks"].as_array().ok_or("transcript tracks missing")? {
                let name = match track["track"].as_str() {
                    Some("microphone") => "mic",
                    Some("playback") => "loopback",
                    _ => return Err("transcript names an unknown track".into()),
                };
                for segment in track["segments"].as_array().ok_or("transcript segments missing")? {
                    lines.push(Line {
                        track: name.into(),
                        start_ms: segment["start_ms"].as_u64().ok_or("segment start missing")?,
                        end_ms: segment["end_ms"].as_u64().ok_or("segment end missing")?,
                        text: segment["text"].as_str().ok_or("segment text missing")?.replace(['\r', '\n'], " "),
                    });
                }
            }
            lines.sort_by_key(|l| (l.start_ms, l.track != "mic"));
            state.segments.push(Done { key: key.clone(), start_ms: capture.start_ms, language: language.clone(), lines });
            let bytes = serde_json::to_vec_pretty(&state)?;
            if bytes.len() > MAX_STATE {
                return Err("the meeting's transcript record exceeded 8 MiB".into());
            }
            // Recorded before the next segment: a crash after this point does not redo it.
            write_whole(folder, &state_name, &bytes)?;
            added += 1;
        }
    }
    let mut files = serde_json::Map::new();
    for (index, language) in config.languages.iter().enumerate() {
        let mut done: Vec<&Done> = state.segments.iter().filter(|d| &d.language == language).collect();
        done.sort_by(|a, b| (a.start_ms, &a.key).cmp(&(b.start_ms, &b.key)));
        let source = (index > 0).then(|| config.languages[0].as_str());
        let raw_name = format!("{prefix}.{language}.md");
        let clean_name = format!("{prefix}.{language}.clean.md");
        let head = Head { event, start_unix, offset_minutes: config.offset_minutes, language, source, segments: done.len() };
        let raw = render_raw(&head, &done);
        let lines: Vec<Line> = done.iter().flat_map(|d| d.lines.iter().cloned()).collect();
        let clean = render_clean(&head, &raw_name, &cleaner.clean(&lines));
        write_whole(folder, &raw_name, raw.as_bytes())?;
        write_whole(folder, &clean_name, clean.as_bytes())?;
        use sha2::{Digest, Sha256};
        files.insert(
            language.clone(),
            json!({"raw":raw_name,"raw_sha256":format!("{:x}", Sha256::digest(raw.as_bytes())),
                   "clean":clean_name,"clean_sha256":format!("{:x}", Sha256::digest(clean.as_bytes())),
                   "segments":done.len()}),
        );
    }
    if let Some(error) = failure {
        return Err(format!("transcribed {added} and stopped (run again to resume): {error}").into());
    }
    let pending = captures
        .iter()
        .map(key_of)
        .collect::<Result<Vec<_>>>()?
        .iter()
        .any(|key| config.languages.iter().any(|l| !state.segments.iter().any(|d| &d.key == key && &d.language == l)));
    let ended = evidence["ended"] == true;
    Ok(json!({"schema":"cpt.meeting-transcript-progress/1","event":event,"start_unix":start_unix,
              "status": if added > 0 { "transcribed" } else { "up-to-date" },
              "added":added,"segments":captures.len(),"ended":ended,"complete":ended && !pending,
              "record":state_name,"files":files}))
}

struct Head<'a> {
    event: &'a str,
    start_unix: u64,
    offset_minutes: i64,
    language: &'a str,
    source: Option<&'a str>,
    segments: usize,
}

/// `unix` seconds as the local date and time (`offset_minutes` from UTC).
fn local(unix: i64, offset_minutes: i64) -> (String, String) {
    let t = unix + offset_minutes * 60;
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Days since 1970-01-01 to a civil date (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (format!("{y:04}-{m:02}-{d:02}"), format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60))
}

fn offset_text(minutes: i64) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    format!("UTC{sign}{:02}:{:02}", minutes.abs() / 60, minutes.abs() % 60)
}

fn head_lines(head: &Head, title: &str, out: &mut String) {
    let (date, time) = local(head.start_unix as i64, head.offset_minutes);
    let language = match head.source {
        Some(source) => format!("{}（{source} の音声から Whisper が訳したもの）", head.language),
        None => head.language.to_owned(),
    };
    out.push_str(&format!(
        "# {title}\n\n- 会議: `{}`\n- 開始: {date} {time}（{}）\n- 言語: {language}\n- 区間: {}\n- 時刻: 発言の時刻（{}）、トラック: mic（マイク）・loopback（再生音）\n\n",
        head.event,
        offset_text(head.offset_minutes),
        head.segments,
        offset_text(head.offset_minutes),
    ));
}

fn line_text(head: &Head, line: &Line) -> String {
    let at = (head.start_unix as i64) + (line.start_ms / 1000) as i64;
    format!("[{}] {}: {}\n", local(at, head.offset_minutes).1, line.track, line.text.trim())
}

fn render_raw(head: &Head, done: &[&Done]) -> String {
    let mut out = String::new();
    head_lines(head, "会議の文字起こし（原本）", &mut out);
    for d in done {
        let at = (head.start_unix as i64) + (d.start_ms / 1000) as i64;
        out.push_str(&format!("<!-- segment {} sha256:{} -->\n", local(at, head.offset_minutes).1, d.key));
        for line in &d.lines {
            out.push_str(&line_text(head, line));
        }
    }
    out
}

fn render_clean(head: &Head, raw: &str, lines: &[Line]) -> String {
    let mut out = String::new();
    head_lines(head, "会議の文字起こし（整形）", &mut out);
    out.push_str(&format!(
        "原本 `{raw}` から、言いよどみと認識の誤り（同じ行の繰り返し、無音で出る定型文）を機械的に除いたものです。時刻は原本と同じです。言葉を確かめるときは原本を読みます。\n\n"
    ));
    for line in lines {
        out.push_str(&line_text(head, line));
    }
    out
}

/// Fillers removed by default. Japanese and phrases are removed only as a whole clause
/// (between punctuation); single English words wherever they stand. `はい` is not one: a
/// repeated `はい` is folded into one, and a lone `はい` (an answer) stays.
const FILLERS: &[&str] = &[
    "えー",
    "えーと",
    "えーっと",
    "えっと",
    "ええと",
    "あのー",
    "あの",
    "そのー",
    "まあ",
    "まぁ",
    "なんか",
    "うーん",
    "んー",
    "あー",
    "um",
    "uh",
    "uhm",
    "erm",
    "hmm",
    "you know",
];

/// Lines Whisper writes over silence or noise (whole lines only).
const HALLUCINATIONS: &[&str] = &[
    "ご視聴ありがとうございました",
    "ご覧いただきありがとうございます",
    "ご覧いただきありがとうございました",
    "チャンネル登録をお願いします",
    "チャンネル登録よろしくお願いします",
    "thank you for watching",
    "thanks for watching",
    "please subscribe",
];

/// Punctuation that bounds a clause.
fn is_punct(c: char) -> bool {
    matches!(c, '、' | '。' | ',' | '，' | '.' | '．' | '!' | '?' | '！' | '？' | '…')
}

fn is_terminal(delim: &str) -> bool {
    delim.chars().any(|c| matches!(c, '。' | '.' | '．' | '!' | '?' | '！' | '？'))
}

/// `s` lowercased, trimmed, with runs of `ー`/`〜`/`~` folded into one `ー`.
fn normalize(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars().flat_map(char::to_lowercase) {
        let c = if matches!(c, '〜' | '~' | '～') { 'ー' } else { c };
        if c == 'ー' && out.ends_with('ー') {
            continue;
        }
        out.push(c);
    }
    out
}

/// `normalize(s)` without its trailing `ー`, when at least two characters remain (`あのー` is
/// `あの`, but `えー` stays `えー`, so `え` alone is no filler).
fn stem(s: &str) -> String {
    let n = normalize(s);
    let cut = n.trim_end_matches('ー');
    if cut.chars().count() >= 2 {
        cut.to_owned()
    } else {
        n
    }
}

/// The deterministic pass that writes the clean transcript from the raw lines.
pub(super) struct Cleaner {
    /// Single English words, removed wherever they stand.
    words: BTreeSet<String>,
    /// Clauses (Japanese, phrases), removed when they are a whole clause.
    clauses: BTreeSet<String>,
}

impl Cleaner {
    pub(super) fn new(extra: &[String]) -> Self {
        let mut words = BTreeSet::new();
        let mut clauses = BTreeSet::new();
        for filler in FILLERS.iter().copied().chain(extra.iter().map(String::as_str)) {
            let n = normalize(filler);
            if n.chars().all(|c| c.is_ascii_alphabetic()) {
                words.insert(n);
            } else {
                clauses.insert(stem(filler));
            }
        }
        Cleaner { words, clauses }
    }

    /// The lines kept, with their text cleaned. Times and tracks are the raw lines'.
    pub(super) fn clean(&self, lines: &[Line]) -> Vec<Line> {
        // A line repeated three times or more in a row on its track is Whisper looping: one stays.
        let mut keep = vec![true; lines.len()];
        for track in ["mic", "loopback"] {
            let idx: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].track == track).collect();
            let mut run = 0;
            while run < idx.len() {
                let text = normalize(&lines[idx[run]].text);
                let mut end = run + 1;
                while end < idx.len() && normalize(&lines[idx[end]].text) == text {
                    end += 1;
                }
                if end - run >= 3 {
                    for &i in &idx[run + 1..end] {
                        keep[i] = false;
                    }
                }
                run = end;
            }
        }
        lines.iter().zip(keep).filter(|(_, k)| *k).filter_map(|(line, _)| self.text(&line.text).map(|text| Line { text, ..line.clone() })).collect()
    }

    fn hallucination(text: &str) -> bool {
        let t = text.trim();
        let bracketed =
            [('[', ']'), ('(', ')'), ('（', '）'), ('【', '】'), ('♪', '♪')].iter().any(|(open, close)| t.starts_with(*open) && t.ends_with(*close));
        let bare = normalize(t.trim_end_matches(|c: char| is_punct(c) || c.is_whitespace()));
        bracketed || HALLUCINATIONS.contains(&bare.as_str())
    }

    /// The cleaned text of one line, or `None` when nothing of it remains.
    pub(super) fn text(&self, text: &str) -> Option<String> {
        if Self::hallucination(text) {
            return None;
        }
        // Clauses and the punctuation after each.
        let mut clauses: Vec<(String, String)> = vec![(String::new(), String::new())];
        for c in text.chars() {
            let last = clauses.last_mut().expect("one clause");
            if is_punct(c) {
                last.1.push(c);
            } else if last.1.is_empty() {
                last.0.push(c);
            } else {
                clauses.push((c.to_string(), String::new()));
            }
        }
        let mut kept: Vec<(String, String)> = Vec::new();
        for (said, delim) in clauses {
            let content = self.clean_words(&said);
            let core = content.trim();
            let n = stem(core);
            let previous = kept.last().map(|(c, _)| stem(c.trim()));
            let japanese = !core.chars().all(|c| c.is_ascii() || c.is_whitespace());
            let drop = if core.is_empty() {
                // Nothing but fillers was said in it.
                !said.trim().is_empty()
            } else {
                self.clauses.contains(&n) || (japanese && previous.as_deref() == Some(n.as_str()))
            };
            if drop {
                // The sentence still ends where it ended.
                if is_terminal(&delim) {
                    if let Some(last) = kept.last_mut().filter(|(_, d)| !is_terminal(d)) {
                        last.1 = delim;
                    }
                }
                continue;
            }
            kept.push((fold_units(&content), delim));
        }
        let mut out: String = kept.into_iter().map(|(c, d)| c + &d).collect();
        out = out.trim().trim_start_matches(|c: char| is_punct(c) || c.is_whitespace()).to_owned();
        (!out.chars().all(|c| is_punct(c) || c.is_whitespace())).then_some(out)
    }

    /// `content` without single-word English fillers, and with a word said three times or
    /// more in a row once.
    fn clean_words(&self, content: &str) -> String {
        if !content.split_whitespace().any(|w| w.chars().all(|c| c.is_ascii_alphabetic() || c == '\'')) {
            return content.to_owned();
        }
        let lead: String = content.chars().take_while(|c| c.is_whitespace()).collect();
        let said: Vec<&str> = content.split_whitespace().filter(|w| !self.words.contains(&normalize(w))).collect();
        let mut words: Vec<&str> = Vec::new();
        let mut i = 0;
        while i < said.len() {
            let mut end = i + 1;
            while end < said.len() && said[end].eq_ignore_ascii_case(said[i]) {
                end += 1;
            }
            // A pair ("had had") is English; a word three times or more is once.
            words.extend_from_slice(if end - i >= 3 { &said[i..i + 1] } else { &said[i..end] });
            i = end;
        }
        if words.is_empty() {
            return String::new();
        }
        format!("{lead}{}", words.join(" "))
    }
}

/// A clause that is one unit of two or more characters said three times or more without a
/// break (`はいはいはい`) is the unit once. Pairs (`いろいろ`, `はいはい`) stay.
fn fold_units(content: &str) -> String {
    let core: Vec<char> = content.trim().chars().collect();
    for unit in 2..=core.len() / 3 {
        if core.len().is_multiple_of(unit) && core.chunks(unit).all(|c| c == &core[..unit]) {
            let lead: String = content.chars().take_while(|c| c.is_whitespace()).collect();
            return format!("{lead}{}", core[..unit].iter().collect::<String>());
        }
    }
    content.to_owned()
}

#[cfg(test)]
mod expire_tests {
    use super::expire;

    #[test]
    fn only_transcripts_older_than_the_days_kept_go() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["m-1-transcript.json", "m-1-transcript.ja.md", "m-1-transcript.ja.clean.md", "m-1-transcript.lock", "m-1.wav", "notes.md"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        let now = std::time::SystemTime::now();
        // Not old yet: nothing goes.
        assert_eq!(expire(dir.path(), 1, now).unwrap()["removed"].as_array().unwrap().len(), 0);
        // Two days on: the transcripts go, the recording and other files stay.
        let later = now + std::time::Duration::from_secs(2 * 86_400);
        let v = expire(dir.path(), 1, later).unwrap();
        assert_eq!(v["removed"].as_array().unwrap().len(), 4, "{v}");
        assert!(dir.path().join("m-1.wav").exists() && dir.path().join("notes.md").exists());
        assert!(expire(dir.path(), 0, now).is_err());
    }

    #[test]
    fn a_lock_a_run_still_holds_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m-1-transcript.lock");
        let held = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).unwrap();
        held.try_lock().unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(2 * 86_400);
        let v = expire(dir.path(), 1, later).unwrap();
        assert_eq!(v["removed"].as_array().unwrap().len(), 0, "{v}");
        assert!(path.exists());
        // Once the run lets go, the old lock goes.
        drop(held);
        let v = expire(dir.path(), 1, later).unwrap();
        assert_eq!(v["removed"], serde_json::json!(["m-1-transcript.lock"]), "{v}");
    }

    /// The interleaving the model check found (docs/formal): run A opens the old lock, expire
    /// takes and removes it, run B makes a new one and holds it, then A's lock succeeds on the
    /// removed file. A lock counts only while its name is still that file.
    #[cfg(unix)]
    #[test]
    fn a_lock_on_a_file_removed_since_it_was_opened_is_not_the_meetings_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m-1-transcript.lock");
        let open = |create| std::fs::OpenOptions::new().create(create).truncate(false).write(true).open(&path).unwrap();
        drop(open(true));
        let a = open(false);
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(2 * 86_400);
        assert_eq!(expire(dir.path(), 1, later).unwrap()["removed"], serde_json::json!(["m-1-transcript.lock"]));
        let b = open(true);
        b.try_lock().unwrap();
        assert!(super::names(&path, &b).unwrap(), "B's lock is the meeting's");
        a.try_lock().unwrap();
        assert!(!super::names(&path, &a).unwrap(), "A's lock is on a removed file: A is busy");
        // B's lock, held, stays.
        drop(a);
        assert_eq!(expire(dir.path(), 1, later).unwrap()["removed"], serde_json::json!([]));
        assert!(path.exists());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaner() -> Cleaner {
        Cleaner::new(&["ですね".to_owned()])
    }

    #[test]
    fn listed_fillers_go_and_a_meaningful_hai_stays() {
        let c = cleaner();
        assert_eq!(c.text("えー、それでは始めます。").as_deref(), Some("それでは始めます。"));
        assert_eq!(c.text("それでは、あのー、次の議題です。").as_deref(), Some("それでは、次の議題です。"));
        assert_eq!(c.text("予算は、まあ、前回のままです。えーと。").as_deref(), Some("予算は、前回のままです。"));
        assert_eq!(c.text("はい、承知しました。").as_deref(), Some("はい、承知しました。"));
        assert_eq!(c.text("はい。").as_deref(), Some("はい。"));
        assert_eq!(c.text("はい、はい、はい、承知しました。").as_deref(), Some("はい、承知しました。"));
        assert_eq!(c.text("はいはいはい").as_deref(), Some("はい"));
        assert_eq!(c.text("いろいろ検討します。").as_deref(), Some("いろいろ検討します。"));
        // Not a whole clause: the demonstrative stays.
        assert_eq!(c.text("あの件ですが、なんか変です。").as_deref(), Some("あの件ですが、なんか変です。"));
        assert_eq!(c.text("え、本当ですか？").as_deref(), Some("え、本当ですか？"));
        // The compartment's own filler.
        assert_eq!(c.text("ですね、来週にします。").as_deref(), Some("来週にします。"));
        assert_eq!(c.text("えー。").as_deref(), None);
        assert_eq!(c.text("So, you know, um, we we we had had a plan.").as_deref(), Some("So, we had had a plan."));
        assert_eq!(c.text("Do you know the date?").as_deref(), Some("Do you know the date?"));
        assert_eq!(c.text("Uh.").as_deref(), None);
    }

    #[test]
    fn hallucinated_and_looping_lines_go() {
        let c = cleaner();
        assert_eq!(c.text("ご視聴ありがとうございました。"), None);
        assert_eq!(c.text("[音楽]"), None);
        assert_eq!(c.text("Thank you for watching!"), None);
        let line = |start: u64, track: &str, text: &str| Line { track: track.into(), start_ms: start, end_ms: start + 500, text: text.into() };
        let lines = vec![
            line(0, "mic", "はい。"),
            line(1000, "loopback", "資料を共有します。"),
            line(2000, "mic", "はい。"),
            line(3000, "loopback", "ありがとうございます。"),
            line(4000, "loopback", "ありがとうございます。"),
            line(5000, "loopback", "ありがとうございます。"),
            line(6000, "loopback", "ご視聴ありがとうございました"),
        ];
        let kept: Vec<(u64, String)> = c.clean(&lines).into_iter().map(|l| (l.start_ms, l.text)).collect();
        // Two answers stay; a line three times in a row is once; the silence line goes.
        assert_eq!(kept, [(0, "はい。".into()), (1000, "資料を共有します。".into()), (2000, "はい。".into()), (3000, "ありがとうございます。".into())]);
    }

    #[test]
    fn local_times_follow_the_offset() {
        // 2026-01-15 01:10:05 UTC.
        assert_eq!(local(1_768_439_405, 540), ("2026-01-15".into(), "10:10:05".into()));
        assert_eq!(local(1_768_439_405, -300), ("2026-01-14".into(), "20:10:05".into()));
        assert_eq!(offset_text(540), "UTC+09:00");
    }

    #[test]
    fn languages_are_the_recordings_own_and_at_most_english() {
        let s = |langs: Value, adapter: &str| json!({"providers":{"p":{"adapter":adapter,"language":"ja"}},"meeting_transcript":{"utc_offset_minutes":540,"languages":langs}});
        assert!(config(&s(json!(["ja", "en"]), "whisper-cpp"), "p").is_ok());
        assert!(config(&s(json!(["en", "ja"]), "whisper-cpp"), "p").is_err());
        assert!(config(&s(json!(["ja", "fr"]), "whisper-cpp"), "p").is_err());
        assert!(config(&s(json!(["ja", "en"]), "command"), "p").is_err());
        assert!(config(&s(json!(["ja", "en", "en"]), "whisper-cpp"), "p").is_err());
        assert!(config(&json!({"providers":{"p":{"language":"ja"}}}), "p").is_err());
    }

    #[cfg(unix)]
    mod with_stubs {
        use super::super::*;
        use crate::SAMPLE_RATE;
        use hound::{SampleFormat, WavSpec, WavWriter};
        use sha2::Digest;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        /// The run under test, waiting out a lock that is busy only for a moment: a process
        /// another test starts at the same time holds a copy of every open file between its
        /// fork and its exec, the lock of a run that just ended included.
        fn progress_with(settings: &Value, folder: &Path, evidence: &Value, provider: &str, fillers: &[String]) -> Result<Value> {
            for _ in 0..50 {
                let out = super::super::progress_with(settings, folder, evidence, provider, fillers)?;
                if out["status"] != "busy" {
                    return Ok(out);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            super::super::progress_with(settings, folder, evidence, provider, fillers)
        }

        fn executable(path: &Path, body: &str) {
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// A stub whisper.cpp: notes `<input> <translated?>` per call, answers one utterance
        /// (in English with -tr). While `budget` holds a number, each call takes one and a
        /// call at 0 fails (a run that stops half-way).
        fn whisper(dir: &Path) -> PathBuf {
            let exe = dir.join("whisper-stub");
            executable(&exe, &format!(
                "#!/bin/sh\nd={d}\nprev=\"\"; out=\"\"; f=\"\"; tr=ja\n\
                 for a in \"$@\"; do [ \"$prev\" = \"-of\" ] && out=\"$a\"; [ \"$prev\" = \"-f\" ] && f=\"$a\"; [ \"$a\" = \"-tr\" ] && tr=en; prev=\"$a\"; done\n\
                 if [ -f $d/budget ]; then n=$(cat $d/budget); [ \"$n\" -le 0 ] && exit 1; echo $((n-1)) > $d/budget; fi\n\
                 echo \"$(basename $f) $tr\" >> $d/calls\n\
                 text='えー、こんにちは'; [ $tr = en ] && text='Um, hello'\n\
                 printf '{{\"transcription\":[{{\"offsets\":{{\"from\":0,\"to\":500}},\"text\":\"%s\"}}]}}' \"$text\" > \"$out.json\"\n",
                d = dir.display()
            ));
            exe
        }

        fn wav(path: &Path, channels: u16) -> String {
            let spec = WavSpec { channels, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: SampleFormat::Int };
            let mut w = WavWriter::create(path, spec).unwrap();
            for _ in 0..SAMPLE_RATE * u32::from(channels) {
                w.write_sample(1000i16).unwrap();
            }
            w.finalize().unwrap();
            format!("{:x}", sha2::Sha256::digest(std::fs::read(path).unwrap()))
        }

        struct Meeting {
            _t: tempfile::TempDir,
            dir: PathBuf,
            settings: Value,
            artifacts: Vec<Value>,
        }

        /// Meeting `m` from 1000 s (09:16:40 at UTC+9): a stereo segment at 1000 and one kept
        /// per track at 1060.
        fn meeting() -> Meeting {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().canonicalize().unwrap();
            let exe = whisper(&dir);
            std::fs::write(dir.join("weights.bin"), b"w").unwrap();
            let settings = json!({ "providers": { "local": { "adapter": "whisper-cpp", "command": exe, "weights": dir.join("weights.bin"),
                                                             "model": "m", "language": "ja" } },
                                   "meeting_transcript": { "utc_offset_minutes": 540, "languages": ["ja", "en"] } });
            let mut artifacts = vec![json!({"kind":"audio","slot":1000,"file":"m-1000.wav","status":"verified",
                                            "sha256":wav(&dir.join("m-1000.wav"), 2),"capture_requested_unix_ms":1_000_500})];
            for track in ["mic", "loopback"] {
                let file = format!("m-1060-{track}.wav");
                let sha = wav(&dir.join(&file), 1);
                artifacts
                    .push(json!({"kind":"audio","slot":1060,"track":track,"file":file,"status":"verified","sha256":sha,"capture_requested_unix_ms":1_060_000}));
            }
            Meeting { _t: t, dir, settings, artifacts }
        }

        impl Meeting {
            fn evidence(&self, artifacts: &[Value], ended: bool) -> Value {
                json!({"event":"m","compartment":"c","folder":self.dir,"start_unix":1000,"end_unix":1200,"ended":ended,"artifacts":artifacts})
            }
            fn read(&self, name: &str) -> String {
                std::fs::read_to_string(self.dir.join(name)).unwrap()
            }
            fn calls(&self) -> Vec<String> {
                std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default().lines().map(str::to_owned).collect()
            }
        }

        #[test]
        fn each_closed_segment_is_transcribed_once_and_a_rerun_adds_nothing() {
            let m = meeting();
            // While recording: only the first segment has closed.
            let out = progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts[..1], false), "local", &[]).unwrap();
            assert_eq!((out["added"].as_u64(), out["complete"].as_bool()), (Some(2), Some(false)), "{out}");
            assert_eq!(m.calls().len(), 4, "two tracks, two languages");
            // The second closes; the first is not transcribed again.
            let out = progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &[]).unwrap();
            assert_eq!((out["added"].as_u64(), out["complete"].as_bool()), (Some(2), Some(true)), "{out}");
            assert_eq!(m.calls().len(), 8);
            let out = progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &[]).unwrap();
            assert_eq!((out["status"].as_str(), out["added"].as_u64()), (Some("up-to-date"), Some(0)));
            assert_eq!(m.calls().len(), 8);
            let ja = m.read("m-1000-transcript.ja.md");
            assert_eq!(ja.matches("<!-- segment").count(), 2, "{ja}");
            // The time of day each was said; the tracks named, also of the segment kept per track.
            assert!(ja.contains("[09:16:40] mic: えー、こんにちは\n[09:16:40] loopback: えー、こんにちは\n"), "{ja}");
            assert!(ja.contains("[09:17:40] mic: えー、こんにちは\n[09:17:40] loopback: えー、こんにちは\n"), "{ja}");
        }

        #[test]
        fn english_is_whisper_s_translation_in_its_own_files() {
            let m = meeting();
            let out = progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &[]).unwrap();
            let calls = m.calls();
            assert_eq!(calls.iter().filter(|c| c.ends_with(" en")).count(), 4, "{calls:?}");
            let mut langs = out["files"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
            langs.sort();
            assert_eq!(langs, ["en", "ja"]);
            let en = m.read("m-1000-transcript.en.md");
            assert!(en.contains("[09:16:40] mic: Um, hello") && !en.contains("こんにちは"), "{en}");
            assert!(en.contains("ja の音声から Whisper が訳した"), "{en}");
        }

        #[test]
        fn the_clean_transcript_drops_fillers_and_leaves_the_raw_one_as_it_was() {
            let m = meeting();
            progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &[]).unwrap();
            let raw = m.read("m-1000-transcript.ja.md");
            let clean = m.read("m-1000-transcript.ja.clean.md");
            assert!(clean.contains("[09:16:40] mic: こんにちは\n") && !clean.contains("えー"), "{clean}");
            assert!(raw.contains("mic: えー、こんにちは"), "{raw}");
            assert!(m.read("m-1000-transcript.en.clean.md").contains("mic: hello\n"));
            // A filler the compartment adds; the raw transcript is still what was said.
            progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &["こんにちは".to_owned()]).unwrap();
            assert!(!m.read("m-1000-transcript.ja.clean.md").contains("mic:"));
            assert_eq!(m.read("m-1000-transcript.ja.md"), raw);
        }

        #[test]
        fn a_run_that_stops_half_way_resumes_without_repeating_a_segment() {
            let m = meeting();
            // Three calls of whisper: the first segment in Japanese, then the English fails.
            std::fs::write(m.dir.join("budget"), "3").unwrap();
            let error = progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &[]).unwrap_err();
            assert!(error.to_string().contains("run again to resume"), "{error}");
            assert_eq!(m.read("m-1000-transcript.ja.md").matches("<!-- segment").count(), 1);
            std::fs::remove_file(m.dir.join("budget")).unwrap();
            let out = progress_with(&m.settings, &m.dir, &m.evidence(&m.artifacts, true), "local", &[]).unwrap();
            assert_eq!((out["added"].as_u64(), out["complete"].as_bool()), (Some(3), Some(true)), "{out}");
            // 3 calls before the stop, 6 after: the Japanese of the first segment was not redone.
            assert_eq!(m.calls().len(), 9);
            for language in ["ja", "en"] {
                assert_eq!(m.read(&format!("m-1000-transcript.{language}.md")).matches("<!-- segment").count(), 2);
            }
        }

        /// A stub cpt: the meeting's evidence (exit `code`), and a glossary adding a filler.
        fn cpt(m: &Meeting, code: u8) -> PathBuf {
            std::fs::write(
                m.dir.join("evidence.json"),
                serde_json::to_vec(
                    &json!({"schema":"cpt.capture-audio/1"})
                        .as_object()
                        .unwrap()
                        .clone()
                        .into_iter()
                        .chain(m.evidence(&m.artifacts, true).as_object().unwrap().clone())
                        .collect::<serde_json::Map<_, _>>(),
                )
                .unwrap(),
            )
            .unwrap();
            let exe = m.dir.join("cpt-stub");
            executable(
                &exe,
                &format!(
                    "#!/bin/sh\ncase \"$1 $2\" in\n\
                 'capture-audio evidence') /bin/cat {d}/evidence.json; exit {code};;\n\
                 'def list') printf '{{\"schema\":\"cpt.def-list/1\",\"items\":[{{\"type\":\"cpt.glossary/1\",\"name\":\"staff\",\"error\":null}}]}}';;\n\
                 'def show') printf '{{\"schema\":\"cpt.def-show/1\",\"content\":{{\"fillers\":[\"こんにちは\"]}}}}';;\n\
                 *) exit 2;;\nesac\n",
                    d = m.dir.display()
                ),
            );
            exe
        }

        #[test]
        fn only_evidence_cpt_authorizes_is_transcribed() {
            let m = meeting();
            let refused = cpt(&m, 1);
            let error = progress(refused.to_str().unwrap(), &m.settings, &m.dir, "m", "local", None).unwrap_err();
            assert!(error.to_string().contains("did not authorize"), "{error}");
            assert!(m.calls().is_empty() && !m.dir.join("m-1000-transcript.json").exists());
            let held = cpt(&m, 0);
            let exe = held.to_str().unwrap();
            // Another occurrence's window is refused too.
            assert!(progress(exe, &m.settings, &m.dir, "m", "local", Some((1000, 1300))).is_err());
            assert!(m.calls().is_empty());
            let out = progress(exe, &m.settings, &m.dir, "m", "local", Some((1000, 1200))).unwrap();
            assert_eq!(out["complete"], true, "{out}");
            // The glossary's filler reached the clean pass.
            assert!(!m.read("m-1000-transcript.ja.clean.md").contains("mic:"));
            // Evidence of another folder is refused.
            let other = tempfile::tempdir().unwrap();
            assert!(progress(exe, &m.settings, &other.path().canonicalize().unwrap(), "m", "local", None).is_err());
        }
    }
}
