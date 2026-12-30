//! Opt-in consumers for versioned extension contracts. Resolution, pinning, size and
//! timeout enforcement remain in Uses::call. Callers decide how to handle absence.
use crate::{
    err,
    recording::Span,
    uses::{Bounds, Called, Uses},
    Error,
};
use serde_json::{json, Value};

pub const DICTATE: &str = "cpt.voice-dictate/1";
pub const TRANSCRIBE: &str = "cpt.meeting-transcribe/1";
pub const READ_NOTE: &str = "cpt.knowledge-read/1";

impl Uses<'_> {
    fn checked(&self, contract: &str, request: Value, bounds: &Bounds, validate: impl FnOnce(&Value) -> Result<(), Error>) -> Result<Called, Error> {
        let result = self.call(contract, &request, bounds)?;
        if let Called::Answer(answer) = &result {
            validate(answer)?;
        }
        Ok(result)
    }

    pub fn dictate(&self, wav_base64: String, bounds: &Bounds) -> Result<Called, Error> {
        self.checked(DICTATE, json!({"wav_base64":wav_base64}), bounds, dictation)
    }

    pub fn transcribe(&self, event: &str, span: Span, hint: Option<&str>, bounds: &Bounds) -> Result<Called, Error> {
        let mut request = json!({"event":event,"start_unix":span.start,"end_unix":span.end});
        if let Some(hint) = hint {
            request["hint"] = json!(hint);
        }
        self.checked(TRANSCRIBE, request, bounds, |v| transcript(v, event, span.start))
    }

    pub fn read_note(&self, owner: &str, note: &str, hash: &str, reference: &str, bounds: &Bounds) -> Result<Called, Error> {
        let request = json!({"owner":owner,"note":note,"sha256":hash,"ref":reference});
        self.checked(READ_NOTE, request, bounds, |v| check_note_revision(v, owner, note, hash, reference))
    }
}

fn dictation(v: &Value) -> Result<(), Error> {
    if !v["text"].is_string() {
        return Err(err("protocol", "the answer has no text (cpt.voice-dictate/1)"));
    }
    Ok(())
}

fn transcript(v: &Value, event: &str, start: i64) -> Result<(), Error> {
    if v["event"] != event || v["start_unix"] != start {
        return Err(err("protocol", "the transcript returned is of another meeting or occurrence"));
    }
    let status = v["status"].as_str();
    if !matches!(status, Some("busy" | "transcribed" | "up-to-date"))
        || v.get("complete").is_some_and(|x| !x.is_boolean())
        || (status == Some("busy") && v["complete"] == true)
        || v.get("files").is_some_and(|x| !x.is_object())
    {
        return Err(err("protocol", "invalid transcript progress"));
    }
    if let Some(files) = v["files"].as_object() {
        for file in files.values() {
            if !file.is_object() {
                return Err(err("protocol", "invalid transcript files"));
            }
            for field in ["raw", "clean"] {
                if file.get(field).is_some_and(|n| !n.as_str().is_some_and(transcript_name)) {
                    return Err(err("protocol", "expected a plain transcript file name"));
                }
            }
        }
    }
    Ok(())
}

/// A file directly in the recording folder, including when replaying an older receipt.
pub fn transcript_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains(['/', '\\', ':']) && !s.chars().any(char::is_control)
}

/// Check the requested revision, including the bytes of the returned note.
/// The caller checks the receiving compartment and its own content limits.
pub fn check_note_revision(v: &Value, owner: &str, note: &str, hash: &str, reference: &str) -> Result<(), Error> {
    let source = &v["source"];
    if v["ref"] != reference
        || source["compartment"] != owner
        || source["note"] != note
        || source["sha256"] != hash
        || !v["text"].as_str().is_some_and(|s| crate::sha256_hex(s) == hash)
    {
        return Err(err("protocol", "unexpected knowledge retrieval"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_bound_to_the_request() {
        assert!(dictation(&json!({"text":42})).is_err());
        assert!(dictation(&json!({"text":"ok"})).is_ok());
        let v = json!({"event":"e","start_unix":1,"status":"busy"});
        assert!(transcript(&v, "e", 1).is_ok());
        assert!(transcript(&v, "f", 1).is_err());
        assert!(transcript(&v, "e", 2).is_err());
        for (key, value) in [("status", json!("other")), ("complete", json!(true)), ("complete", json!("true")), ("files", json!({"ja":{"raw":"..\\x"}}))] {
            let mut bad = v.clone();
            bad[key] = value;
            assert_eq!(transcript(&bad, "e", 1).unwrap_err().kind, "protocol");
        }
        for invalid in ["", "..", "a/b", "a\\b", "C:x", "one\ntwo"] {
            assert!(!transcript_name(invalid));
        }
        let hash = crate::sha256_hex("memo");
        let mut record = json!({"ref":"r","source":{"compartment":"a","note":"n","sha256":hash},"text":"memo"});
        assert!(check_note_revision(&record, "a", "n", &hash, "r").is_ok());
        assert!(check_note_revision(&record, "a", "n", &hash, "other").is_err());
        assert!(check_note_revision(&record, "b", "n", &hash, "r").is_err());
        record["text"] = json!("changed");
        assert!(check_note_revision(&record, "a", "n", &hash, "r").is_err());
    }
}
