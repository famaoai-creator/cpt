//! `<config>/ext/meeting.toml`, checked once, here.

use crate::{Result, SOON};
use cpt_client::{name, Cpt, Error};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub struct Settings {
    /// A folder of the compartment served.
    pub folder: PathBuf,
    pub compartment: String,
    pub snapshot: PathBuf,
    pub max_age: i64,
    pub source: String,
    /// The meetings recorded under a grant for their exact times.
    pub events: BTreeSet<String>,
    pub transcripts: Option<Transcripts>,
    pub join: Option<Join>,
}

pub struct Transcripts {
    pub by: By,
    pub publish: bool,
    /// A `.txt` in the folder of the recordings: how names and terms are written.
    pub prompt_file: Option<String>,
}

/// Who transcribes.
pub enum By {
    /// Whoever the person lets: `[cpt.uses.transcribe]`.
    Use,
    /// Voice, at the path and with the provider `[voice]` names (the older setting).
    Voice { command: PathBuf, provider: String },
}

pub struct Join {
    /// An absolute program and its arguments; the link is added last.
    pub command: Vec<String>,
    pub hosts: Vec<String>,
    /// The folder of the marks, one per meeting opened.
    pub opened: PathBuf,
}

fn line(value: &Value, key: &str, max: usize) -> Result<String> {
    value.as_str().filter(|s| name::line_ok(s, max)).map(str::to_owned).ok_or_else(|| format!("{key} must be text of at most {max} characters").into())
}

fn absolute(value: &Value, key: &str) -> Result<PathBuf> {
    let path = PathBuf::from(line(value, key, 1000)?);
    if !path.is_absolute() {
        return Err(format!("{key} must be an absolute path").into());
    }
    Ok(path)
}

fn list(value: &Value, key: &str, most: usize, max: usize) -> Result<Vec<String>> {
    let items = value.as_array().filter(|a| a.len() <= most).ok_or_else(|| Error::from(format!("{key} must be a list of at most {most}")))?;
    items.iter().map(|x| line(x, key, max)).collect()
}

/// `value` as a table with none but `keys`.
fn table<'a>(value: &'a Value, what: &str, keys: &[&str]) -> Result<&'a Map<String, Value>> {
    let table = value.as_object().ok_or_else(|| Error::from(format!("{what} must be a table")))?;
    match table.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("{what} has unknown key {k:?}").into()),
        None => Ok(table),
    }
}

/// A host name in lower case, or `*.` and the name it is under.
fn host_ok(host: &str) -> bool {
    let labels: Vec<&str> = host.strip_prefix("*.").unwrap_or(host).split('.').collect();
    labels.len() > 1 && labels.iter().all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

/// Whether the meetings are transcribed, and by whom. `declared`: the person wrote
/// `[cpt.uses.transcribe]`; with `[voice]` too, nobody can say which of them is meant.
fn transcripts(settings: &Value, declared: bool) -> Result<Option<Transcripts>> {
    let (what, value, by) = match (settings.get("voice"), settings.get("transcript"), declared) {
        (Some(_), _, true) => {
            return Err("ext/meeting.toml has both [voice] and [cpt.uses.transcribe]: remove [voice] (publish and prompt_file go in [transcript])".into())
        }
        (Some(_), Some(_), false) => return Err("ext/meeting.toml has both [voice] and [transcript]: [transcript] goes with [cpt.uses.transcribe]".into()),
        (Some(voice), None, false) => {
            table(voice, "voice", &["command", "provider", "publish", "prompt_file"])?;
            let by = By::Voice { command: absolute(&voice["command"], "voice.command")?, provider: line(&voice["provider"], "voice.provider", 100)? };
            ("voice", voice, by)
        }
        (None, Some(_), false) => return Err("ext/meeting.toml has [transcript] and nobody to transcribe: declare [cpt.uses.transcribe]".into()),
        (None, None, false) => return Ok(None),
        (None, transcript, true) => {
            let value = transcript.unwrap_or(&Value::Null);
            if !value.is_null() {
                table(value, "transcript", &["publish", "prompt_file"])?;
            }
            ("transcript", value, By::Use)
        }
    };
    let prompt_file = value.get("prompt_file").map(|v| line(v, &format!("{what}.prompt_file"), 200)).transpose()?;
    if prompt_file.as_ref().is_some_and(|p| p.contains(['/', '\\']) || p.starts_with('.') || !p.ends_with(".txt")) {
        return Err(format!("{what}.prompt_file must be a plain .txt file name in the folder of the recordings").into());
    }
    let publish = value.get("publish").map_or(Some(true), Value::as_bool).ok_or_else(|| Error::from(format!("{what}.publish must be true or false")))?;
    Ok(Some(Transcripts { by, publish, prompt_file }))
}

fn join(value: &Value) -> Result<Join> {
    if table(value, "join", &["command", "hosts", "opened"])?.len() != 3 {
        return Err("join has command, hosts and opened".into());
    }
    let command = list(&value["command"], "join.command", 20, 1000)?;
    if !command.first().is_some_and(|c| Path::new(c).is_absolute()) {
        return Err("join.command is a list: an absolute program and its arguments".into());
    }
    let hosts = list(&value["hosts"], "join.hosts", 50, 253)?;
    if hosts.is_empty() || !hosts.iter().all(|h| host_ok(h)) {
        return Err("join.hosts is a list of host names in lower case (*.zoom.us for the names under zoom.us)".into());
    }
    let opened = absolute(&value["opened"], "join.opened")?;
    if !opened.is_dir() {
        return Err("join.opened must be an existing folder".into());
    }
    Ok(Join { command, hosts, opened })
}

/// The settings the person wrote, for the compartment their `folder` is in: one the accepted
/// `[cpt] scopes` names.
pub fn read(cpt: &Cpt) -> Result<Settings> {
    let answer = cpt.call_within(&["settings", "meeting"], "cpt.settings/1", 1 << 20, SOON)?;
    if !answer.held || answer.value["ext"] != "meeting" || !answer.value["settings"].is_object() {
        return Err("cpt did not return ext/meeting.toml settings".into());
    }
    let s = &answer.value["settings"];
    table(s, "ext/meeting.toml", &["folder", "calendar_snapshot", "max_snapshot_age_seconds", "source", "events", "voice", "transcript", "join"])?;
    let folder = absolute(&s["folder"], "folder")?;
    let folder = folder.canonicalize().map_err(cpt_client::files::failed("open", &folder))?;
    let place = cpt.clone().in_dir(&folder).call_within(&["which", "."], "cpt.which/1", 1 << 20, SOON)?.value;
    let compartment = place["compartment"].as_str().filter(|_| place["label_dir"].is_string()).ok_or("folder must be inside a CPT compartment")?;
    let scopes = list(&answer.value["scopes"], "ext/meeting.toml [cpt] scopes", 256, 100)?;
    if !scopes.iter().any(|x| x == "*" || x == compartment) {
        return Err("ext/meeting.toml [cpt] scopes does not include this compartment".into());
    }
    let max_age = s.get("max_snapshot_age_seconds").map_or(Some(300), Value::as_i64).filter(|n| (1..=3600).contains(n));
    let source = s.get("source").map_or(Some("transcripts"), Value::as_str).unwrap_or_default();
    name::check("source", source)?;
    Ok(Settings {
        compartment: compartment.to_owned(),
        snapshot: absolute(&s["calendar_snapshot"], "calendar_snapshot")?,
        max_age: max_age.ok_or("max_snapshot_age_seconds must be 1–3600")?,
        source: source.to_owned(),
        events: s.get("events").map(|e| list(e, "events", 256, 300)).transpose()?.unwrap_or_default().into_iter().collect(),
        transcripts: transcripts(s, cpt_client::uses::declared(&answer.value, crate::transcript::USE))?,
        join: s.get("join").map(join).transpose()?,
        folder,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hosts_are_names_and_a_star_stands_only_for_what_is_under_one() {
        assert!(["meet.google.com", "*.zoom.us"].into_iter().all(host_ok));
        assert!(["*", "*.us", "zoom", "Zoom.us", "a..b", "*.*.us", "https://zoom.us", "zoom.us/", ""].into_iter().all(|h| !host_ok(h)));
    }

    #[test]
    fn who_transcribes_is_said_in_one_place() {
        let voice = json!({ "command": if cfg!(windows) { "C:\\v" } else { "/v" }, "provider": "local" });
        assert!(transcripts(&json!({}), false).unwrap().is_none());
        assert!(matches!(transcripts(&json!({ "voice": voice }), false).unwrap().unwrap().by, By::Voice { .. }));
        let used = transcripts(&json!({}), true).unwrap().unwrap();
        assert!(matches!(used.by, By::Use) && used.publish && used.prompt_file.is_none());
        let used = transcripts(&json!({ "transcript": { "publish": false, "prompt_file": "x.txt" } }), true).unwrap().unwrap();
        assert!(!used.publish && used.prompt_file.as_deref() == Some("x.txt"));
        for (settings, declared) in [
            (json!({ "voice": voice }), true),
            (json!({ "voice": voice, "transcript": {} }), false),
            (json!({ "transcript": {} }), false),
            (json!({ "transcript": { "command": "/v" } }), true),
            (json!({ "transcript": { "prompt_file": "../x.txt" } }), true),
            (json!({ "transcript": 1 }), true),
        ] {
            assert!(transcripts(&settings, declared).is_err(), "{settings} {declared}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn voice_and_join_take_only_what_they_know() {
        let voice = |v: &Value| transcripts(&json!({ "voice": v }), false);
        assert!(voice(&json!({ "command": "/v", "provider": "local" })).unwrap().unwrap().publish);
        for bad in [
            json!({ "command": "v", "provider": "local" }),
            json!({ "command": "/v" }),
            json!({ "command": "/v", "provider": "local", "publish": 1 }),
            json!({ "command": "/v", "provider": "local", "prompt_file": "../x.txt" }),
            json!({ "command": "/v", "provider": "local", "other": 1 }),
        ] {
            assert!(voice(&bad).is_err(), "{bad}");
        }
        let good = json!({ "command": ["/usr/bin/open"], "hosts": ["*.zoom.us"], "opened": std::env::temp_dir() });
        assert!(join(&good).is_ok());
        for (key, value) in
            [("command", json!(["open"])), ("command", json!([])), ("hosts", json!([])), ("hosts", json!(["*"])), ("opened", json!("/none/such"))]
        {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(join(&bad).is_err(), "{bad}");
        }
        assert!(join(&json!({ "command": ["/x"], "hosts": ["a.b"] })).is_err());
    }
}
