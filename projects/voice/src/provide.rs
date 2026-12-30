//! `provide <provider> <contract>`: what Voice does for another extension's program
//! (`[cpt.provides]` in ext/voice.toml), one JSON request in and one answer out. Which
//! provider transcribes is in that command, never in the request.

use super::{meeting_transcript, utterance, with_hint, Cpt, Result, UTTERANCE_MAX_BYTES};
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;

pub(super) const TRANSCRIBE: &str = "cpt.meeting-transcribe/1";
pub(super) const EXPIRE: &str = "cpt.meeting-transcripts-expire/1";
pub(super) const DICTATE: &str = "cpt.voice-dictate/1";
const MAX_REQUEST: u64 = 64 * 1024;
/// The longest utterance's WAV in base64, and the rest of its request.
const MAX_DICTATION: u64 = (UTTERANCE_MAX_BYTES as u64).div_ceil(3) * 4 + 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dictate {
    schema: String,
    compartment: String,
    wav_base64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcribe {
    schema: String,
    compartment: String,
    event: String,
    start_unix: u64,
    end_unix: u64,
    #[serde(default)]
    hint: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expire {
    schema: String,
    compartment: String,
    keep_days: u64,
}

fn request<T: serde::de::DeserializeOwned>(bytes: &[u8], contract: &str, schema: impl Fn(&T) -> &str) -> Result<T> {
    let request: T = serde_json::from_slice(bytes).map_err(|e| format!("not a {contract} request: {e}"))?;
    if schema(&request) != contract {
        return Err(format!("not a {contract} request").into());
    }
    Ok(request)
}

pub(super) fn answer(exe: &str, provider: &str, contract: &str, input: impl Read) -> Result<Value> {
    if ![TRANSCRIBE, EXPIRE, DICTATE].contains(&contract) {
        return Err(format!("Voice does not provide {contract}: {TRANSCRIBE}, {EXPIRE} or {DICTATE}").into());
    }
    let bytes = cpt_client::files::read_at_most(input, if contract == DICTATE { MAX_DICTATION } else { MAX_REQUEST })?;
    let cpt = Cpt::new(exe);
    let settings = cpt.extension_settings("voice")?;
    if contract == DICTATE {
        let asked = request::<Dictate>(&bytes, contract, |r| &r.schema)?;
        let wav = base64::engine::general_purpose::STANDARD.decode(&asked.wav_base64).map_err(|_| "wav_base64 is not base64")?;
        let mut heard = utterance(&settings, provider, &wav)?;
        heard["schema"] = json!(contract);
        heard["compartment"] = json!(asked.compartment);
        return Ok(heard);
    }
    let folder = Path::new(Cpt::path_setting(&settings, "folder")?).canonicalize()?;
    if contract == EXPIRE {
        let asked = request::<Expire>(&bytes, contract, |r| &r.schema)?;
        // Nothing of the request names a recording, so whose folder it is is asked here.
        let place = cpt.in_dir(&folder).call_bounded(&["which", "."], "cpt.which/1", 1 << 20)?.value;
        if place["compartment"] != asked.compartment.as_str() {
            return Err(format!("the Voice folder is not in compartment {}", asked.compartment).into());
        }
        let done = meeting_transcript::expire(&folder, asked.keep_days, std::time::SystemTime::now())?;
        return Ok(json!({ "schema": contract, "compartment": asked.compartment, "keep_days": asked.keep_days, "removed": done["removed"] }));
    }
    let asked = request::<Transcribe>(&bytes, contract, |r| &r.schema)?;
    if !cpt_client::name::line_ok(&asked.event, 300) || asked.event.starts_with('-') {
        return Err("event is not the id of a recording".into());
    }
    let hint = asked.hint.map_or_else(Vec::new, |name| vec!["--prompt-file".to_owned(), name]);
    let settings = with_hint(&settings, provider, &folder, &hint)?;
    let window = Some((asked.start_unix, asked.end_unix));
    let mut done = meeting_transcript::progress(exe, &settings, &folder, &asked.event, provider, window, Some(&asked.compartment))?;
    done["schema"] = json!(contract);
    done["compartment"] = json!(asked.compartment);
    // Also when another run is at it.
    done["start_unix"] = json!(asked.start_unix);
    Ok(done)
}
