//! `provide <provider> <contract>`: what Voice does for another extension's program
//! (`[cpt.provides]` in ext/voice.toml), one JSON request in and one answer out. Which
//! provider transcribes is in that command, never in the request.

use super::{meeting_transcript, utterance, with_hint, Cpt, Result, UTTERANCE_MAX_BYTES};
use base64::Engine;
use cpt_client::uses::provide;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(super) const TRANSCRIBE: &str = cpt_client::contracts::TRANSCRIBE;
pub(super) const EXPIRE: &str = "cpt.meeting-transcripts-expire/1";
pub(super) const DICTATE: &str = cpt_client::contracts::DICTATE;
const MAX_REQUEST: u64 = 64 * 1024;
/// The longest utterance's WAV in base64, and the rest of its request.
const MAX_DICTATION: u64 = (UTTERANCE_MAX_BYTES as u64).div_ceil(3) * 4 + 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dictate {
    wav_base64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcribe {
    event: String,
    start_unix: u64,
    end_unix: u64,
    #[serde(default)]
    hint: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expire {
    keep_days: u64,
}

pub(super) fn answer(exe: &str, provider: &str, contract: &str, input: impl Read) -> std::result::Result<Value, cpt_client::Error> {
    match contract {
        TRANSCRIBE => provide(contract, input, MAX_REQUEST, |c, asked| transcribe(exe, provider, c, asked)),
        EXPIRE => provide(contract, input, MAX_REQUEST, |c, asked| expire(exe, c, asked)),
        DICTATE => provide(contract, input, MAX_DICTATION, |_, asked| dictate(exe, provider, asked)),
        _ => Err(format!("Voice does not provide {contract}: {TRANSCRIBE}, {EXPIRE} or {DICTATE}").into()),
    }
}

fn dictate(exe: &str, provider: &str, asked: Dictate) -> Result<Value> {
    let wav = base64::engine::general_purpose::STANDARD.decode(&asked.wav_base64).map_err(|_| "wav_base64 is not base64")?;
    utterance(&Cpt::new(exe).extension_settings("voice")?, provider, &wav)
}

fn settings_and_folder(cpt: &Cpt) -> Result<(Value, PathBuf)> {
    let settings = cpt.extension_settings("voice")?;
    let folder = Path::new(Cpt::path_setting(&settings, "folder")?).canonicalize()?;
    Ok((settings, folder))
}

fn expire(exe: &str, compartment: &str, asked: Expire) -> Result<Value> {
    let cpt = Cpt::new(exe);
    let (_, folder) = settings_and_folder(&cpt)?;
    // Nothing of the request names a recording, so whose folder it is is asked here.
    let place = cpt.in_dir(&folder).call_bounded(&["which", "."], "cpt.which/1", 1 << 20)?.value;
    if place["compartment"] != compartment {
        return Err(format!("the Voice folder is not in compartment {compartment}").into());
    }
    let done = meeting_transcript::expire(&folder, asked.keep_days, std::time::SystemTime::now())?;
    Ok(json!({ "keep_days": asked.keep_days, "removed": done["removed"] }))
}

fn transcribe(exe: &str, provider: &str, compartment: &str, asked: Transcribe) -> Result<Value> {
    if !cpt_client::name::line_ok(&asked.event, 300) || asked.event.starts_with('-') {
        return Err("event is not the id of a recording".into());
    }
    let (settings, folder) = settings_and_folder(&Cpt::new(exe))?;
    let hint = asked.hint.map_or_else(Vec::new, |name| vec!["--prompt-file".to_owned(), name]);
    let settings = with_hint(&settings, provider, &folder, &hint)?;
    let window = Some((asked.start_unix, asked.end_unix));
    let mut done = meeting_transcript::progress(exe, &settings, &folder, &asked.event, provider, window, Some(compartment))?;
    // Also when another run is at it.
    done["start_unix"] = json!(asked.start_unix);
    Ok(done)
}
