//! A meeting's transcript: Voice writes it as the segments close, and once it is complete it
//! goes to the compartment's intake.

use crate::calendar::Meeting;
use crate::settings::Voice;
use crate::{Result, SOON};
use cpt_client::{files, run_bounded, Cpt, Limits};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// What `cpt intake put` takes of one file.
const MAX_TRANSCRIPT: u64 = 256 << 10;
const VOICE: Limits = Limits { within: Some(Duration::from_secs(900)), stdout: 1 << 20, stderr: 512, own_group: false };

/// How far Voice is.
pub struct Progress {
    status: String,
    pub complete: bool,
    files: Value,
    compartment: String,
    folder: PathBuf,
}

impl Progress {
    pub fn report(&self) -> Value {
        json!({ "status": self.status, "complete": self.complete, "files": self.files,
                "evidence_compartment": self.compartment, "evidence_folder": self.folder })
    }
}

/// Have Voice transcribe what closed since the last tick (it keeps what it did), in the folder
/// cpt's evidence names, of this occurrence of the meeting only.
pub fn progress(client: &Cpt, cpt: &str, voice: &Voice, meeting: &Meeting, compartment: &str) -> Result<Progress> {
    let evidence = client.recorded(&meeting.id, meeting.span, meeting.granted)?;
    if evidence.compartment != compartment {
        return Err("meeting evidence is for another compartment".into());
    }
    let folder = evidence.folder()?.to_owned();
    if !folder.is_dir() {
        return Err("meeting evidence does not name an existing recording folder".into());
    }
    let mut command = Command::new(&voice.command);
    command.current_dir(&folder).args(["--settings", cpt, "transcribe-progress", &meeting.id, &voice.provider]);
    if let Some(prompt) = &voice.prompt_file {
        command.args(["--prompt-file", prompt]);
    }
    command.args(["--window", &evidence.span.start.to_string(), &evidence.span.end.to_string()]);
    let ran = run_bounded(&mut command, None, &VOICE).map_err(|e| format!("voice transcription did not finish: {e}"))?;
    if !ran.status.success() {
        return Err(format!("voice transcription failed: {}", String::from_utf8_lossy(&ran.stderr).replace(cpt_client::name::control, " ")).into());
    }
    let out: Value = serde_json::from_slice(&ran.stdout).map_err(|_| "voice transcription did not answer JSON")?;
    if out["schema"] != "cpt.meeting-transcript-progress/1" || out["event"] != meeting.id.as_str() {
        return Err("voice did not confirm this meeting's transcript".into());
    }
    if out["start_unix"] != evidence.span.start {
        return Err("voice returned a transcript for another occurrence".into());
    }
    Ok(Progress {
        status: out["status"].as_str().unwrap_or("unknown").to_owned(),
        complete: out["complete"] == true,
        files: out.get("files").cloned().unwrap_or_else(|| json!({})),
        compartment: evidence.compartment,
        folder,
    })
}

/// The first language's clean transcript: its language, its plain file name and its hash.
fn first_clean(files: &Value) -> Option<(&str, &str, &Value)> {
    // The keys of a JSON object here are in order.
    files.as_object()?.iter().find_map(|(language, item)| {
        let name = item["clean"].as_str().filter(|n| !n.is_empty() && !n.contains(['/', '\\']) && !n.starts_with('.') && n.ends_with(".md"))?;
        Some((language.as_str(), name, &item["clean_sha256"]))
    })
}

/// Whether the event's id can start a file name of the intake.
fn file_name_ok(id: &str) -> bool {
    id.len() <= 80 && id.starts_with(|c: char| c.is_ascii_alphanumeric()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The name the transcript is put in under, its language and its bytes: those Voice named.
fn named<'a>(done: &'a Progress, meeting: &Meeting) -> std::result::Result<(String, &'a str, Vec<u8>), String> {
    let (language, file, hash) = first_clean(&done.files).ok_or("no-clean-transcript")?;
    let name = format!("{}-{}.md", meeting.id, meeting.span.start);
    if !file_name_ok(&meeting.id) || name.len() > 100 {
        return Err("event id is not a plain intake file name".into());
    }
    let path = done.folder.join(file);
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("voice named a transcript that is not a plain file".into());
    }
    let bytes = files::read_file_at_most(&path, MAX_TRANSCRIPT).map_err(|e| match files::too_large(&e) {
        Some(_) => "transcript exceeds cpt intake put's 256 KiB limit".to_owned(),
        None => files::failed("read", &path)(e),
    })?;
    if bytes.is_empty() || std::str::from_utf8(&bytes).is_err() {
        return Err("transcript is empty or not UTF-8".into());
    }
    if *hash != cpt_client::sha256_hex(&bytes) {
        return Err("transcript does not match the SHA-256 voice reported".into());
    }
    Ok((name, language, bytes))
}

/// Put the complete transcript in `source`, once: cpt keeps the first of a name.
pub fn publish(client: &Cpt, source: &str, done: &Progress, meeting: &Meeting) -> Result<Value> {
    let (name, language, bytes) = match named(done, meeting) {
        Ok(found) => found,
        Err(why) if why == "no-clean-transcript" => return Ok(json!({ "status": why })),
        Err(why) => return Ok(json!({ "status": "not-published", "reason": why })),
    };
    // cpt reads the file after this program has: it is given a private copy of the bytes whose
    // hash was checked, never the transcript itself, which may change.
    let copy = (|| {
        let mut copy = tempfile::Builder::new().prefix("cpt-meeting-transcript-").suffix(".md").tempfile()?;
        copy.write_all(&bytes)?;
        copy.as_file().sync_all()?;
        Ok::<_, std::io::Error>(copy.into_temp_path())
    })()
    .map_err(|e| format!("a private copy of the transcript: {e}"))?;
    let file = copy.to_str().ok_or("the temporary folder's path is not text")?;
    let args = ["intake", "put", &done.compartment, source, "--name", &name, "--file", file];
    let answer = match client.call_within(&args, "cpt.intake-put/1", 1 << 20, SOON) {
        Ok(answer) => answer,
        Err(e) if e.message.contains("already there") => return Ok(json!({ "status": "already-present", "name": name, "language": language })),
        Err(e) => return Err(e),
    };
    if !answer.held || answer.value["compartment"] != done.compartment.as_str() || answer.value["source"] != source {
        return Err("cpt did not confirm transcript intake".into());
    }
    Ok(json!({ "status": "published", "name": name, "language": language, "sha256": answer.value["sha256"] }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpt_client::recording::Span;

    #[test]
    fn only_the_bytes_voice_named_are_put_in() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("clean.md"), "transcript").unwrap();
        let meeting = |id: &str| Meeting { id: id.into(), span: Span { start: 10, end: 20 }, confirmed: true, granted: false, join_url: Value::Null };
        let done = |file: &str, hash: Value| Progress {
            status: "added".into(),
            complete: true,
            files: json!({ "en": { "clean": file, "clean_sha256": hash }, "ja": { "clean": "other.md" } }),
            compartment: "company-a".into(),
            folder: dir.path().into(),
        };
        let hash = json!(cpt_client::sha256_hex("transcript"));
        let (name, language, bytes) = named(&done("clean.md", hash.clone()), &meeting("meet-1")).map(|(n, l, b)| (n, l.to_owned(), b)).unwrap();
        assert_eq!((name.as_str(), language.as_str(), bytes.as_slice()), ("meet-1-10.md", "en", b"transcript".as_slice()));
        assert!(named(&done("clean.md", json!(cpt_client::sha256_hex("original"))), &meeting("meet-1")).unwrap_err().contains("SHA-256"));
        assert!(named(&done("clean.md", Value::Null), &meeting("meet-1")).is_err());
        assert!(named(&done("none.md", hash.clone()), &meeting("meet-1")).unwrap_err().contains("plain file"));
        assert!(named(&done("clean.md", hash), &meeting("bad/name")).unwrap_err().contains("file name"));
        // A path is never taken; the next language is.
        assert_eq!(first_clean(&done("../clean.md", Value::Null).files).unwrap().1, "other.md");
    }

    #[test]
    fn an_event_id_is_a_file_name_only_when_plain() {
        assert!(file_name_ok("good-name_1.a"));
        assert!(["bad/name", ".hidden", "", "a b", "日"].into_iter().all(|id| !file_name_ok(id)));
        assert!(!file_name_ok(&"a".repeat(81)));
    }
}
